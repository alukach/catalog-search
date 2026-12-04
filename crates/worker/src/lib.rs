//! HTTP in, D1 out. The STAC API itself (landing page, conformance, links, paging) is
//! `stac-server`'s `Api`; `backend` answers its questions from D1 through `catalog-core`'s SQL.
//! This only moves bytes between the runtime and them.

mod backend;

use backend::D1Backend;
use catalog_core::{api as docs, Problem};
use percent_encoding::percent_decode_str;
use stac::api::{CollectionSearch, GetCollectionSearch};
use stac_server::{Api, Backend};
use worker::*;

type Reply = std::result::Result<Response, Failure>;

/// A `Problem` to answer with. Anything the runtime raises becomes the opaque 500 through `?`,
/// its cause going to the log; the orphan rule keeps that `From` from living on `Problem`.
struct Failure(Problem);

impl From<Problem> for Failure {
    fn from(p: Problem) -> Self {
        Self(p)
    }
}

impl From<Error> for Failure {
    fn from(e: Error) -> Self {
        console_error!("{e}");
        Self(Problem::internal())
    }
}

impl From<stac_server::Error> for Failure {
    fn from(e: stac_server::Error) -> Self {
        Self(match e {
            stac_server::Error::BadRequest(detail) => Problem::bad(detail),
            // `backend` already logged its cause and says nothing about it.
            stac_server::Error::Backend(_) => Problem::internal(),
            e => {
                console_error!("{e}");
                Problem::internal()
            }
        })
    }
}

impl From<serde_json::Error> for Failure {
    fn from(e: serde_json::Error) -> Self {
        console_error!("{e}");
        Self(Problem::internal())
    }
}

#[event(fetch)]
async fn fetch(req: Request, env: Env, _ctx: Context) -> Result<Response> {
    let url = req.url()?;
    let base = url.origin().ascii_serialization();
    let mut resp = match route(&req, &url, &env, &base).await {
        Ok(r) => r,
        Err(Failure(p)) => problem(&p)?,
    };
    let h = resp.headers_mut();
    h.set("access-control-allow-origin", "*")?;
    h.set("access-control-allow-methods", "GET, HEAD, OPTIONS")?;
    h.set("access-control-allow-headers", "*")?;
    Ok(resp)
}

async fn route(req: &Request, url: &Url, env: &Env, base: &str) -> Reply {
    match req.method() {
        Method::Options => return Ok(Response::empty()?.with_status(204)),
        Method::Get | Method::Head => {}
        _ => return Err(Problem::method_not_allowed().into()),
    }
    let api = Api::new(D1Backend::new(env.d1("DB")?, base), base)?
        .id("source-coop-catalog-search")
        .description("Search the Source Cooperative metadata catalog as STAC Collections.");
    match url.path().trim_end_matches('/') {
        "" => json(&api.root().await?, "application/json"),
        "/api" => json_str(docs::openapi(base), "application/vnd.oai.openapi+json;version=3.0"),
        "/api.html" => {
            let mut r = Response::empty()?.with_status(302);
            r.headers_mut().set("location", "https://github.com/alukach/catalog-search#readme")?;
            Ok(r)
        }
        "/conformance" => json(&api.conformance(), "application/json"),
        "/collection-queryables" => json(&api.backend.collection_queryables(), "application/schema+json"),
        "/collections" => collections(url, &api).await,
        p => match p.strip_prefix("/collections/") {
            Some(id) => collection(&decode(id), &api).await,
            None => Err(Problem::not_found(format!("no resource at {p}")).into()),
        },
    }
}

async fn collections<B: Backend>(url: &Url, api: &Api<B>) -> Reply {
    let search = serde_urlencoded::from_str::<GetCollectionSearch>(url.query().unwrap_or(""))
        .map_err(|e| e.to_string())
        .and_then(|get| CollectionSearch::try_from(get).map_err(|e| e.to_string()))
        .and_then(|s| s.valid().map_err(|e| e.to_string()))
        .map_err(|e| Problem::bad(format!("invalid query: {e}")))?;
    json(&api.collection_search(search).await?, "application/json")
}

async fn collection<B: Backend>(id: &str, api: &Api<B>) -> Reply {
    match api.collection(id).await? {
        Some(c) => json(&c, "application/json"),
        None => Err(Problem::not_found(format!("no collection `{id}`")).into()),
    }
}

fn json<T: serde::Serialize>(body: &T, content_type: &str) -> Reply {
    json_str(serde_json::to_string(body)?, content_type)
}

fn json_str(body: String, content_type: &str) -> Reply {
    let mut r = Response::ok(body)?;
    let h = r.headers_mut();
    h.set("content-type", content_type)?;
    // The index is rebuilt daily; a few minutes at the edge costs nothing in freshness.
    h.set("cache-control", "public, max-age=300")?;
    Ok(r)
}

fn problem(p: &Problem) -> Result<Response> {
    let mut r = Response::ok(p.json())?.with_status(p.status);
    r.headers_mut().set("content-type", "application/problem+json")?;
    Ok(r)
}

/// Collection ids contain a slash (`account/product`), which clients may send as `%2F`.
fn decode(s: &str) -> String {
    percent_decode_str(s).decode_utf8_lossy().into_owned()
}

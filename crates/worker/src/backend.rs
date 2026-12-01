//! A `stac-server` backend over D1: collection search through the SQL `catalog-core` builds.
//! Item search is not offered (this catalog has no items) and the backend is read-only.

use std::sync::Arc;

use catalog_core::{
    api,
    cql::Bind,
    search::{self, Params},
    Problem, BASE,
};
use serde::Deserialize;
use serde_json::{Map, Value};
use stac::api::{
    stream_pages, CollectionSearch, Collections, CollectionsClient, Filter, ItemCollection, ItemsClient, Search,
    StreamItemsClient, TransactionClient,
};
use stac::{Collection, Item};
use stac_server::{Backend, Error};
use worker::send::{SendFuture, SendWrapper};
use worker::{console_error, D1Database, D1PreparedStatement, D1Type};

type Result<T> = std::result::Result<T, Error>;

/// Per request: it carries the API origin that stored documents leave as `{{BASE}}`.
#[derive(Clone)]
pub struct D1Backend {
    // D1 handles are !Send; a Worker request runs on one thread, so the wrapper never trips.
    db: Arc<SendWrapper<D1Database>>,
    base: Arc<str>,
}

#[derive(Deserialize)]
struct DocRow {
    doc: String,
}

#[derive(Deserialize)]
struct CountRow {
    n: f64,
}

impl D1Backend {
    pub fn new(db: D1Database, base: &str) -> Self {
        Self { db: Arc::new(SendWrapper::new(db)), base: base.into() }
    }

    fn collection_from(&self, doc: &str) -> Result<Collection> {
        Ok(serde_json::from_str(&doc.replace(BASE, &self.base))?)
    }

    async fn search_collections(&self, params: Params) -> Result<Collections> {
        let q = search::build(&params).map_err(problem)?;
        let rows = prepare(&self.db, &q.rows_sql, &q.rows_binds)?;
        let count = prepare(&self.db, &q.count_sql, &q.count_binds)?;
        // One round trip for both.
        let mut results = self.db.batch(vec![rows, count]).await.map_err(internal)?.into_iter();
        let (Some(rows), Some(count)) = (results.next(), results.next()) else {
            return Err(internal("D1 returned fewer results than statements"));
        };
        let docs = rows.results::<DocRow>().map_err(internal)?;
        let matched = count.results::<CountRow>().map_err(internal)?.first().map_or(0.0, |c| c.n) as u64;

        let collections = docs.iter().map(|r| self.collection_from(&r.doc)).collect::<Result<Vec<_>>>()?;
        let mut page = Collections::from(collections);
        page.number_matched = Some(matched);
        let token = |n: u32| Map::from_iter([("token".to_owned(), Value::String(n.to_string()))]);
        if u64::from(q.offset) + u64::from(q.limit) < matched {
            page.next = Some(token(q.offset + q.limit));
        }
        if q.offset > 0 {
            page.prev = Some(token(q.offset.saturating_sub(q.limit)));
        }
        Ok(page)
    }
}

/// A bad request stays a bad request; anything else is opaque to the caller.
fn problem(p: Problem) -> Error {
    if p.status == 400 {
        Error::BadRequest(p.detail)
    } else {
        internal(p)
    }
}

/// The cause goes to the log; the caller learns nothing that could leak a query.
fn internal(cause: impl std::fmt::Display) -> Error {
    console_error!("{cause}");
    Error::Backend("the request could not be completed".into())
}

fn prepare(db: &D1Database, sql: &str, binds: &[Bind]) -> Result<D1PreparedStatement> {
    // JS numbers are doubles: integers beyond i32 go as Real, which SQLite compares exactly up
    // to 2^53, far past any size or count here.
    let vals: Vec<D1Type> = binds
        .iter()
        .map(|b| match b {
            Bind::Text(s) => D1Type::Text(s),
            Bind::Real(r) => D1Type::Real(*r),
            Bind::Int(i) => i32::try_from(*i).map_or(D1Type::Real(*i as f64), D1Type::Integer),
        })
        .collect();
    db.prepare(sql).bind_refs(&vals).map_err(internal)
}

fn params(s: &CollectionSearch) -> Params {
    let (filter, filter_lang) = match &s.filter {
        None => (None, None),
        Some(Filter::Cql2Text(t)) => (Some(t.clone()), Some("cql2-text".to_owned())),
        Some(Filter::Cql2Json(j)) => (Some(Value::Object(j.clone()).to_string()), Some("cql2-json".to_owned())),
    };
    Params {
        bbox: s.bbox.map(|b| Vec::<f64>::from(b).iter().map(f64::to_string).collect::<Vec<_>>().join(",")),
        datetime: s.datetime.clone(),
        q: s.q.clone(),
        filter,
        filter_lang,
        sortby: (!s.sortby.is_empty()).then(|| s.sortby.iter().map(ToString::to_string).collect::<Vec<_>>().join(",")),
        limit: s.limit.map(|l| l.to_string()),
        token: s.additional_fields.get("token").map(|t| t.as_str().map_or_else(|| t.to_string(), str::to_owned)),
    }
}

impl CollectionsClient for D1Backend {
    type Error = Error;

    /// Empty: `Api::root` lists every collection as a child, which this catalog's size makes
    /// pointless. Collections are reached by search.
    async fn collections(&self) -> Result<Vec<Collection>> {
        Ok(Vec::new())
    }

    fn collection(&self, id: &str) -> impl std::future::Future<Output = Result<Option<Collection>>> + Send {
        let id = id.to_owned();
        SendFuture::new(async move {
            let stmt = prepare(&self.db, "SELECT doc FROM collections WHERE id = ?", &[Bind::Text(id)])?;
            let row = stmt.first::<DocRow>(None).await.map_err(internal)?;
            row.map(|r| self.collection_from(&r.doc)).transpose()
        })
    }
}

impl ItemsClient for D1Backend {
    type Error = Error;

    async fn search(&self, _: Search) -> Result<ItemCollection> {
        Err(Error::Unsupported("item search"))
    }
}

impl StreamItemsClient for D1Backend {
    type Error = Error;

    async fn search_stream(
        &self,
        search: Search,
    ) -> Result<impl futures_core::Stream<Item = std::result::Result<stac::api::Item, Error>> + Send> {
        let page = ItemsClient::search(self, search.clone()).await?;
        Ok(stream_pages(self.clone(), search, page))
    }
}

impl TransactionClient for D1Backend {
    type Error = Error;

    async fn add_collection(&mut self, _: Collection) -> Result<()> {
        Err(Error::ReadOnly)
    }

    async fn add_item(&mut self, _: Item) -> Result<()> {
        Err(Error::ReadOnly)
    }
}

impl Backend for D1Backend {
    fn has_item_search(&self) -> bool {
        false
    }

    fn has_filter(&self) -> bool {
        false
    }

    fn has_collection_search(&self) -> bool {
        true
    }

    fn has_collection_filter(&self) -> bool {
        true
    }

    fn collection_search(
        &self,
        search: CollectionSearch,
    ) -> impl std::future::Future<Output = Result<Collections>> + Send {
        SendFuture::new(async move { self.search_collections(params(&search)).await })
    }

    fn collection_queryables(&self) -> Value {
        serde_json::from_str(&api::queryables(&self.base)).unwrap_or_default()
    }
}

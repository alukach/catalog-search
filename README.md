# catalog-search

[![api-validation](https://github.com/alukach/catalog-search/actions/workflows/smoke.yml/badge.svg)](https://github.com/alukach/catalog-search/actions/workflows/smoke.yml)

This project indexes the [Source Cooperative metadata catalog](https://github.com/source-cooperative/metadata-catalog) into Cloudflare D1. It serves the index as a STAC API with Collection Search. Demo: https://catalog-search.alukach.workers.dev

## How it works

The system has two paths. The write path builds the index. The read path answers requests.

**Write path.** This path runs once a day.

```mermaid
flowchart TB
    A[catalog.jsonl] -->|"one collection per line"| B[indexer]
    B -->|"writes SQL: schema, rows, keywords, bboxes, FTS"| C[out/load.sql]
    C -->|"replaces the index"| D["wrangler d1 execute"]
    D -->|"loads into"| E[(D1)]
```

**Read path.** This path runs for each request.

```mermaid
flowchart TB
    C["client: GET /collections?q=…&bbox=…&filter=…"] --> W[worker]
    W -->|"creates for each request"| A["stac-server Api"]
    A -->|"collection_search"| B[D1Backend]
    B -->|"search parameters"| S["catalog-core: SQL builder"]
    S -->|"SQL and bound values"| B
    B -->|"rows and count, one batch"| D[(D1)]
    B -->|"page of collections"| A
    A -->|"adds links and paging"| W
    W -->|"JSON response"| C
```

The worker does these steps for each request:

1. The worker reads the query string into `CollectionSearch` parameters. A bad value gives a 400 response.
2. `stac-server` calls `D1Backend::collection_search`.
3. `catalog-core` converts the parameters and the CQL2 filter into one SQL query. Every value is a bound parameter.
4. D1 runs the rows query and the count query in one batch.
5. `D1Backend` parses each stored document into a STAC Collection and adds the paging cursors.
6. `stac-server` adds the `self`, `next` and `prev` links. The worker sends the JSON.

`stac-server` comes from [rustac](https://github.com/stac-utils/rustac). This project uses a fork that adds Collection Search. Refer to [docs/rustac-upstreaming.md](docs/rustac-upstreaming.md) for the changes and the reason for each one.

| crate | runs as | does |
|---|---|---|
| `crates/core` | native + wasm | schema, catalog entry → rows, search parameters and CQL2 → SQL, queryables, OpenAPI definition. `cql2` writes the SQL for comparisons; this crate writes it for the spatial, temporal and keyword operators |
| `crates/indexer` | native CLI | `catalog.jsonl` → one SQL file that replaces the index |
| `crates/worker` | wasm (Workers) | HTTP routing, and `D1Backend`, which implements the `stac-server` backend trait over D1 |

The indexer and the worker share `core`. The code that writes the index is the code that reads it.

## Run it

Needs Rust with the `wasm32-unknown-unknown` target, and Node 22+ (wrangler 4.114 and later). `.nvmrc` says `22`.

```sh
npm install --prefix crates/worker
curl -L -o catalog.jsonl https://github.com/source-cooperative/metadata-catalog/releases/latest/download/catalog.jsonl

npm run index        # catalog.jsonl -> out/load.sql
npm run db:migrate   # local D1
npm run db:load
npm run dev          # http://127.0.0.1:8787   (first run fetches the rustac fork, builds the wasm, installs worker-build 0.9 into .tools/)

npm test             # 33 tests; 16 of them run against a real SQLite
npm run e2e          # 21 checks of the running API against jq over the raw catalog
```

## Deploy

Two things deploy separately, because they change at different rates and need different credentials: the **Worker** (on every push, by Cloudflare's GitHub app) and the **data** (daily, by a GitHub Action). Workers Builds only runs on a push, and its default token has Workers Scripts, KV and R2 access but not D1, so it can't load the index.

**1. Create the database, once.**

```sh
cd crates/worker && npx wrangler d1 create catalog-search
```

Put the `database_id` it prints into `crates/worker/wrangler.toml`, replacing the all-zeros placeholder, and commit it. The id isn't a secret.

**2. Connect the repo in Cloudflare** (Workers & Pages → Create → Import a repository → this repo) with:

| setting | value |
|---|---|
| Root directory | `crates/worker` |
| Build command | `npm run build` |
| Deploy command | `npx wrangler deploy` |

`npm run build` installs `worker-build` 0.9 into `.tools/` and builds the wasm. It compiles `worker-build` itself without optimisation, to shorten the first install. The worker is built with the release profile in `Cargo.toml` (`opt-level = "s"`, LTO). It is the same command `wrangler dev` runs locally. Workers Builds doesn't read `[build]` in `wrangler.toml`, which is why it is set in the dashboard too.

**3. Let GitHub load the data.** Add repository secrets `CLOUDFLARE_API_TOKEN` (an API token with *D1: Edit*) and `CLOUDFLARE_ACCOUNT_ID`, then run the **load index** workflow once (Actions → load index → Run workflow). After that it runs daily, applying migrations and replacing the index from the catalog's latest release. Until the secrets exist it skips itself with a notice instead of failing. The `ci` workflow runs `cargo fmt --check`, the tests, clippy and a wasm build on every push and pull request; `.githooks/pre-commit` runs the format and clippy checks locally (`npm install` enables it, or `git config core.hooksPath .githooks`).

The `stac-server` version runs as a second worker, `catalog-search-rustac` (https://catalog-search-rustac.alukach.workers.dev), on the same D1 database. Deploy it with `npx wrangler deploy --name catalog-search-rustac` from `crates/worker`. It passes the 21 checks and the validator (2026-12-01).

Run by hand against a real account (alukach, 2026-11-21): migrate, load, `wrangler deploy` and the 21 checks, which all pass against the deployed Worker. Not yet run: the Workers Builds connection (it needs a dashboard step; the Cloudflare GitHub app has to be authorised) and the scheduled `load index` workflow with real secrets.

## API

| | |
|---|---|
| `GET /` | STAC landing page |
| `GET /conformance` | conformance classes (only what is implemented and tested) |
| `GET /api` | OpenAPI definition (paths only) |
| `GET /api.html` | redirects to this README |
| `GET /collections` | Collection Search |
| `GET /collections/{account}/{product}` | one collection (`%2F` works too) |
| `GET /collection-queryables` | JSON Schema of what a filter can name |

`/collections` parameters: `bbox`, `datetime`, `q`, `filter` (+ `filter-lang`, default `cql2-text`), `sortby`, `limit` (default 10, max 100), `token`. They combine with AND.

```sh
# text, place, time and a CQL2 filter together
curl -G localhost:8787/collections \
  --data-urlencode 'q=forest,tree cover' \
  --data-urlencode 'bbox=-80,-20,-40,10' \
  --data-urlencode 'datetime=2015-01-01/..' \
  --data-urlencode "filter=total_bytes > 1000000 AND A_OVERLAPS(keywords, ('remote-sensing','land-cover'))"

# cql2-json works the same way
curl -G localhost:8787/collections --data-urlencode filter-lang=cql2-json \
  --data-urlencode 'filter={"op":"s_intersects","args":[{"property":"geometry"},{"bbox":[-10,35,30,60]}]}'
```

**Queryables:** `id title description license account_id product_id data_mode featured total_bytes object_count created updated keywords geometry datetime`.

**CQL2 supported:** `AND OR NOT`, `= <> < <= > >=` (property–property too), `BETWEEN`, `IN`, `LIKE`, `IS NULL`, `CASEI`, `S_INTERSECTS` / `S_DISJOINT`, `T_INTERSECTS` / `T_DISJOINT` / `T_BEFORE` / `T_AFTER` / `T_DURING`, `A_CONTAINS` / `A_CONTAINEDBY` / `A_EQUALS` / `A_OVERLAPS` (on `keywords`). Anything else is a 400 that names the operator. Errors are RFC 9457 `application/problem+json`.

`q` is the STAC basic free-text search: comma-separated terms, any may match, each matched as a phrase, over title, description and keywords, ranked by BM25 (title ×10, keywords ×5).

## Schema

```mermaid
erDiagram
    collections ||--o{ collection_keywords : "cid = rowid"
    collections ||--o{ collection_bbox : "cid = rowid"
    collections ||--o| collections_fts : "rowid"

    collections {
        TEXT id UK "account_id/product_id"
        TEXT account_id
        TEXT product_id
        TEXT title
        TEXT description
        TEXT license
        TEXT data_mode
        INTEGER featured
        INTEGER total_bytes
        INTEGER object_count
        TEXT created
        TEXT updated
        TEXT dt_start
        TEXT dt_end
        INTEGER has_bbox
        TEXT doc "collection JSON, {{BASE}} placeholder"
    }
    collection_keywords {
        INTEGER cid PK
        TEXT term PK
    }
    collection_bbox {
        INTEGER id PK "rtree"
        REAL minx
        REAL maxx
        REAL miny
        REAL maxy
        INTEGER cid "auxiliary"
    }
    collections_fts {
        TEXT title "fts5"
        TEXT description
        TEXT keywords
    }
```

## Design

- **D1 holds three indexes beside the document.** FTS5 for text; an R\*Tree for bbox; a keyword table, because neither SQLite nor D1's metadata filters can match inside an array.
- **One R\*Tree row per bbox.** A collection can carry several, and `id` must be unique, so the owning collection rides in an auxiliary column (`+cid`). A box with west > east crosses the antimeridian and is stored as two.
- **The stored document is parsed on each request.** `D1Backend` replaces `{{BASE}}` with the request origin and parses the document into a `stac::Collection`. `stac-server` then sets the links. The previous worker spliced the stored JSON and did not parse it. Measured against the deployed old worker on the same D1, the difference was inside the network noise (100 collections: 0.25–0.27 s against 0.22–0.57 s from a laptop).
- **`Api::root` does not list collections.** `D1Backend::collections()` returns an empty list, because a child link for each collection is too large for this catalog.
- **Bindings, never splicing.** Every value in a filter is a bound parameter, in the order its `?` appears. D1 allows 100 per query, so a larger filter is refused with a 400 instead of failing in D1.
- **`cql2` writes the SQL for the generic operators.** The crate has a SQLite dialect (`to_sqlite_with`). It handles comparisons, `BETWEEN`, `IN`, `LIKE`, `IS NULL` and `CASEI`, and it returns each value as a bound parameter. `LIKE` becomes `GLOB`, because CQL2's `LIKE` is case-sensitive and SQLite's is not. `catalog-core` maps each property to its column. It writes the SQL for the operators that depend on this schema: spatial (R\*Tree), temporal (the `dt_start` and `dt_end` columns) and array (the keyword table).
- **What gets indexed.** Public, enabled entries with a STAC body (484 → 481 here; 321 `seed`/`unregistered` inventory-only entries are skipped). Heavy optional parts (`summaries`, `assets`) are dropped from a document over 40 KB because D1 rejects a statement over 100 KB; one entry has a 790 KB `summaries`.

### Rust, not TypeScript

`cql2` is native Rust, so Rust gets it with no wrapper, and the indexer shares its code with the worker. Rust is not why it's fast: the request is dominated by the D1 round trip (one, since rows and count go in a batch), and a TypeScript worker would spend about the same. The wasm was 1.0 MB (363 KB gzipped) before the worker adopted `stac-server`. The adoption added about 0.26 MB raw and 90 KB gzipped (measured with `cargo build --release`). Both sizes are well inside Workers' limits. Locally a query takes ~4–5 ms (miniflare). Deployed, p50 was about 110 ms from a laptop to the remote D1, which includes the network round trip and is not a server-side figure.

## What was checked

- 16 of the 33 tests run on a real SQLite (FTS5 and R\*Tree included), loaded from `fixtures/sample.jsonl`, a slice of the real catalog. bbox, datetime, keyword and temporal results are compared with brute force in Rust; scalar filters are compared with cql2's own evaluator, so the translator and cql2 can't drift apart unnoticed.
- `npm run e2e` runs the live Worker against `jq` over the raw `catalog.jsonl`. All 21 agree, including a world-sized bbox and one across the antimeridian. The same 21 checks pass against the deployed `catalog-search-rustac` worker that uses the cql2 SQLite dialect (version `33085448`).
- `stac-api-validator` reports no errors against that worker. It reports one warning for the stac-check recommendations about `summaries` and link titles.
- The cql2 dialect has its own tests in cql2-rs. 144 queries of its shared operator corpus select the same rows in SQLite as expected. 11 are refused (spatial, `ACCENTI`, `^`). 4 differ, because a date column compared with a `TIMESTAMP` literal does not match as text.

Both found real bugs in the first draft: an R\*Tree `id` can't repeat, and boxes with a hair of latitude overshoot (`-90.0000051`) had been dropped, hiding five global datasets from every bbox query.

## Not verified, and limits

- **Workers Builds.** Not connected yet, so `npm run build` has not run on its image; the docs don't say whether that image has a Rust toolchain. If the build fails there on `rustup` or `cargo`, that is why. The `load index` workflow has only been run without secrets, where it skips itself.
- **Remote D1 and R\*Tree: verified.** The migration (R\*Tree with the `+cid` auxiliary column, and FTS5) applied to a real remote D1, and the 2.86 MB load file went in in about 2 seconds. Local D1 is the stricter one: workerd only enabled R\*Tree on 2026-07-17, so an older wrangler refuses `CREATE VIRTUAL TABLE … rtree` with `SQLITE_AUTH`. Cloudflare's D1 page still lists only FTS5, JSON and math as supported extensions, so treat R\*Tree as working but undocumented.
- **Spatial literals other than a bbox are compared by their envelope.** A collection's geometry is its bboxes, so a rectangle is exact; a polygon can over-match, never under-match. For that reason `S_INTERSECTS` works but the spatial conformance classes are not claimed. Likewise the `T_` and `A_` functions work but aren't claimed as full classes.
- **Dirty extents in the catalog.** Overshoot is clamped. A few global products have west slightly greater than east (`-179.9375` / `-179.979`); by STAC's rule that is a box crossing the antimeridian, i.e. nearly the whole globe, and it is indexed that way.
- Entries with no known bbox are invisible to `bbox` and `S_INTERSECTS`. Unbounded datetimes (`null`) match any `datetime`, as STAC defines it.
- Only the first temporal interval is indexed; every bbox is.
- No `/items`, no `POST`, no authentication. Public data only.
- Not done: synonym expansion from the catalog's `_synonyms.json`, tuned ranking weights, `fields`, scheduled re-indexing. The load file replaces everything and has not been shown to be atomic on remote D1.
- `.tools/` holds a project-local `worker-build` 0.9, because the globally installed 0.7.5 rejects `worker` 0.9.

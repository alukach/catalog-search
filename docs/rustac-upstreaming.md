# Changes to rustac, and where they are going

The worker serves the API through [rustac](https://github.com/stac-utils/rustac)'s `stac-server`,
using a fork, [`alukach/rustac`](https://github.com/alukach/rustac), until collection search is
upstream. This file is the ledger: what we changed there, why, and what is left to propose. Work on
the fork freely; add or update an entry here in the same change, so each row can become an upstream
PR without re-deriving its reason.

`crates/worker/Cargo.toml` depends on a fork branch; `Cargo.lock` pins the commit.

## How the fork is kept

- Each unit is one branch, stacked on the one before. Commits are conventional (`feat(api): ...`),
  as upstream expects, so a branch can be opened as a PR unchanged.
- Never commit a change that is only about this catalog to the fork. Catalog-specific code lives in
  `crates/worker/src/backend.rs` here.
- To send a unit upstream: open a PR from the same branch against `stac-utils/rustac:main`. A PR's
  base repository can't be changed after it is opened, so PRs opened on the fork for review are
  re-created upstream (same branch, same commits; review comments don't carry over). A stacked unit
  is opened against `main` only after the unit below it merges, or with the lower commits noted in
  the description.

## Stack

| # | Branch | Commit | Upstream |
|---|--------|--------|----------|
| 1 | `collection-search/types` | `15699ea` | [#1191](https://github.com/stac-utils/rustac/pull/1191) (units 1 to 3) |
| 2 | `collection-search/server` (on 1) | `bff7953` | #1191 |
| 3 | `collection-search/memory-backend` (on 2) | `d4f7fa1` | #1191 |
| 4 | `collection-search/out-of-tree-backends` (on 3) | `42dc65d` | not proposed |

The worker pins unit 4. Unit 4 adds `Error::Backend`, which a backend outside `stac-server` needs.
The review of #1191 removed it from unit 2 because nothing in the crate uses it.

## Cuts after the review of #1191

- Removed `filter_crs` from `CollectionSearch`. No backend reads it.
- Removed `Api::collection_queryables`. The worker calls `api.backend.collection_queryables()`.
- Removed the 501 mapping for `Error::Unsupported`. The route never calls an unsupported backend.
- `MemoryBackend` serializes each collection once, and `sort` returns a new `Vec`.

## Review of `collection-search/server` (2026-12-01)

A code review of the first two units found seven points. The fork now holds the fixes, amended into
the unit they belong to.

| Point | Result |
|---|---|
| `conformsTo` lists the CQL2 URIs twice when a backend has both item filter and collection filter | Fixed in 1. `Conformance` adds a URI only if it is not listed. |
| Two `queryables` links in the root document, the collection one first | Fixed in 2. The collection link needs search and filter support, and it follows the item link. |
| A GET request can fail with a 500 after the query ran | Fixed in 2. The links are built first, and a failure is a 400. |
| `sortby=`, `sortby=a,` and `limit=0` reach the backend | Fixed in 1. Empty sort segments are dropped. An empty field name and `limit=0` are errors (`Error::InvalidSearch`). |
| The `valid()` doctest passes on a parse error | Fixed in 1. The doctest uses RFC 3339 timestamps. |
| `Error::Unsupported` is a 500 | Fixed in 2. It is a 501. |
| No test of the positive path in 2 | Not changed. The tests are in 3, which has the first backend that searches. Open 2 and 3 together. |

Decisions kept as they were:

- Date-only `datetime` values (`2020-01-01`) get a 400. `Items::valid` does the same, and the first
  worker did too. STAC requires RFC 3339.
- `COLLECTION_SEARCH_URIS` claims free-text and sort together with core. A backend that supports
  only some of them needs separate flags. No backend needs that yet.

### 1. `collection-search/types` (crate `stac`)

What: `CollectionSearch` / `GetCollectionSearch` (bbox, datetime, `q`, filter, sortby, limit, extra
fields such as `token`), the collection-search conformance URIs, `Conformance::collection_search()`
and `collection_search_filter()`, and `number_matched`, `number_returned`, `next`, `prev` on
`Collections`.

Why: the collection-search extension has no types in rustac, so no server can offer it.
`Collections` could not carry the totals or paging cursors a search returns.

Decisions a reviewer may ask about:

- A new struct rather than reusing `Items`: `Items` carries `fields` and `query`, which don't apply
  to collections.
- `CollectionSearch::valid` does not call `Bbox::is_valid`, which rejects `xmin > xmax`. The spec
  allows that for a box crossing the antimeridian, and a worldwide catalog needs it. The same
  limitation exists for `Items` (`// TODO handle antimeridian` in `bbox.rs`); fixing it there
  changes item search, so it is its own PR (see *Not yet proposed*).
- Conformance URIs are the ones `stac-api-validator` accepts against this catalog.

### 2. `collection-search/server` (crate `stac-server`)

What: default methods on `Backend` (`has_collection_search`, `has_collection_filter`,
`collection_search`, `collection_queryables`), `Api::collection_search` (self/next/prev links),
conformance and a landing-page link that appear only when the backend opts in, the axum
`/collections` query handling and `/collection-queryables`, and `Error::BadRequest`,
`Error::Backend`, `Error::Unsupported`.

Why: a backend defined outside this crate (D1, here) needs a way to offer search without every
existing backend changing; default methods keep pgstac and DuckDB untouched. `BadRequest` lets a
bad filter be a 400 instead of a 500; `Backend` lets an external backend report a failure.

Also: `Api::set_collection_links` adds an `items` link only if the backend has item search; it was
unconditional, which dangles for a catalog with no items.

### 3. `collection-search/memory-backend` (crate `stac-server`)

What: `MemoryBackend` implements collection search (`q`, bbox including the antimeridian, datetime,
CQL2 filter, sortby, token paging) with tests at backend, `Api` and route level.

Why: gives the feature a reference implementation and makes 2 testable end to end. Without it, the
tests for 2 can only show that nothing happens.

## Not yet proposed

- **`Bbox::is_valid` and the antimeridian.** Affects item search too; a separate PR with its own
  tests.
- **`Api::root` lists every collection as a child.** Costly for a catalog of thousands. Here
  `D1Backend::collections()` returns an empty list to avoid it. Upstream fix: skip children when the
  backend can search collections, or cap them.
- **`Backend` requires `TransactionClient` and `StreamItemsClient`.** A read-only, search-only
  backend implements both as stubs. Splitting `Backend` into read and write halves would remove that.
- **Futures must be `Send`.** D1 handles are not; `D1Backend` wraps them in workers-rs
  `SendWrapper`/`SendFuture`, which is sound on Workers (one thread per request). Worth a note in
  upstream docs rather than a change.
- **Typed documents on the hot path.** `Api` returns `Collection` structs, so every page is parsed
  and re-serialised, where the previous worker spliced stored JSON. Measured from a laptop to the
  deployed workers on the same D1 (3 requests each, 2026-12-01): 10 collections took 0.11–0.15 s
  against 0.12–0.30 s for the old worker; 100 collections took 0.25–0.27 s against 0.22–0.57 s.
  The difference is inside the network noise, so the parse is not a visible cost at this size. It is
  not a server-side figure.
- **`/api.html`.** rustac's redoc page is private to the crate; here it redirects to the README.
- **`/collection-queryables` naming.** Matches what `stac-api-validator` accepts today; check
  against the extension text before proposing.

## Evidence

Against the fork's `collection-search/out-of-tree-backends`, locally and on the deployed prototype
(https://catalog-search-rustac.alukach.workers.dev): `scripts/e2e.sh` (21 checks against jq over the
raw catalog) passes, and `stac-api-validator` (core, collections) reports no errors. The wasm grew by
0.26 MB raw, 90 KB gzipped.

## Changes to cql2-rs

`catalog-core` also depends on a change to [cql2-rs](https://github.com/developmentseed/cql2-rs).
The branch is `feat/sqlite-dialect` on [`alukach/cql2-rs`](https://github.com/alukach/cql2-rs),
on upstream `main` (v0.6.1). It is not yet a PR. `crates/core/Cargo.toml` depends on the branch,
and `Cargo.lock` pins commit `fff38ed`. Move the pin only with `cargo update -p "git+https://github.com/alukach/cql2-rs?branch=feat%2Fsqlite-dialect#cql2@0.6.1"`, because `stac` also depends on the crates.io `cql2`, so `-p cql2` is ambiguous.

What: `ToSqliteSql::to_sqlite` and `to_sqlite_with`, in `src/sqlite.rs`. They return a `SqliteQuery`
(`sql` with `?` placeholders, and `params`). A column resolver maps each property to SQL and can
refuse it. Each rewrite starts from the AST that `ToSqlAst` builds, as `ToDuckSQL` does.

Why: `catalog-core` had about 100 lines that turned comparisons, `LIKE`, `BETWEEN`, `IN` and `IS NULL`
into SQLite. Nothing in them is specific to this catalog.

Decisions a reviewer may ask about:

- Timestamps are UTC text, because SQLite has no timestamp type. A fraction of a second rounds to the whole second that keeps the comparison true, and an equality with a fraction is an error. A date column
  compared with a `TIMESTAMP` literal gives wrong answers. The module documents this.
- `^` is refused, because SQLite builds do not all have math functions. `%` is written with `CAST`,
  because SQLite's `%` is integer-only.
- Spatial functions are refused. A caller that has a spatial index writes that SQL itself, as this
  catalog does.
- The test runs the shared operator corpus on a real SQLite: 144 queries match, 11 are refused, and
  4 differ for the date reason above.

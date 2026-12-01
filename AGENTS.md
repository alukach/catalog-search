# AGENTS.md

This repository is a proof of concept. It indexes the Source Cooperative catalog into Cloudflare D1
and serves it as a STAC API with Collection Search. Commit directly to `main`.

## Keep the README true

The README is the description of how the system works. A reader must be able to understand the
system from the README alone.

- Update the README in the same commit as any change to the request flow, the index schema, the
  API, the deploy steps or the limits.
- Keep the two diagrams (write path, read path) in step with the code. Change a diagram when you
  add, remove or rename a component it shows.
- Delete a statement that is no longer true. Do not leave it with a note.
- Put what was verified, and what was not, in the sections "What was checked" and "Not verified,
  and limits". Do not claim more than a command output shows.

### Writing style: ASD-STE100 (Simplified Technical English)

Write all README text and project docs in this style.

- Write short sentences. Procedures: 20 words or fewer. Descriptions: 25 words or fewer.
- Write one idea in each sentence and one topic in each paragraph.
- Use the active voice and the simple present tense. Write "The worker sends the JSON", not "The
  JSON is sent by the worker".
- Use one word for one thing. If the text says "worker" once, it never says "function" or "service"
  for the same thing.
- Use imperative verbs for steps, and number the steps.
- Use words from plain technical English. Do not use idioms, jokes or figurative language.
- Keep the articles ("the", "a"). Do not drop them to save space.
- Do not use "etc.", "and so on" or "e.g.". List the items, or write "for example".
- Use a table or a list for 3 or more parallel items.

### Diagrams

Use Mermaid for flows and schemas. Label each arrow with the thing that moves along it. Lay flows
out top to bottom.

## The rustac fork

The worker depends on a fork of [rustac](https://github.com/stac-utils/rustac),
`alukach/rustac`, by git branch. `Cargo.lock` pins the commit.

- Work on the fork freely, but keep each unit of change on its own branch, stacked on the branch
  before it. Use conventional commit messages (`feat(api): ...`), as upstream does.
- Put only general changes in the fork. Code that is specific to this catalog stays in
  `crates/worker/src/backend.rs`.
- Record every fork change in `docs/rustac-upstreaming.md` in the same commit that starts to use
  it: what changed, why, and what a reviewer can ask. This file is how each branch becomes an
  upstream pull request.
- Move a branch pin in `crates/worker/Cargo.toml` only with `cargo update -p stac-server`, and
  commit the new `Cargo.lock`.

## Checks before a commit

```sh
cargo fmt --check
cargo test
cargo clippy --all-targets
cargo clippy -p catalog-worker --target wasm32-unknown-unknown
```

If the change touches the worker or the SQL builder, also run `npm run dev` and `npm run e2e`. All
21 checks must pass. Run `stac-api-validator` (see `.github/workflows/smoke.yml`) when the change
affects the API shape.

Do not stage `crates/worker/package.json` if it only has the owner's local build tweaks.

## Deploy

The worker deploys to the `alukach` Cloudflare account. `crates/worker/wrangler.toml` names the D1
database. Deploy with `npx wrangler deploy` from `crates/worker`. Run `npx wrangler whoami` first,
and confirm that the account is the one that owns the D1 database.

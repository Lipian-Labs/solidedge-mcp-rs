# se-index

The Solid Edge API index: it will parse the IDL files, help pages and samples of the user's own copy of the Solid Edge SDK into a local SQLite full-text database and answer the `se_api_*` lookup tools from it. Phase 1 in [`docs/plan.md`](../../docs/plan.md).

The SDK and the index built from it never enter this repository. Tests use hand-written synthetic fixtures under `tests/fixtures/`, each marked `SYNTHETIC FIXTURE`; tests that need the real SDK are `#[ignore]`.

Status: placeholder, nothing implemented yet.

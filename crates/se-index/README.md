# se-index

The Solid Edge API index: it will parse the IDL files, help pages and samples of the user's own copy of the Solid Edge SDK into a local SQLite full-text database and answer the `se_api_*` lookup tools from it. Phase 1 in [`docs/plan.md`](../../docs/plan.md).

The SDK and the index built from it never enter this repository. Tests use hand-written synthetic fixtures under `tests/fixtures/`, each marked `SYNTHETIC FIXTURE`; tests that need the real SDK are `#[ignore]`.

Status: the IDL parser (`se_index::idl`) is in place: it reads the SDK's IDL files into typed libraries, interfaces and dispinterfaces with their members in late-bound shape, coclasses, enums, typedefs and module constants, and reports what it skipped as line-numbered diagnostics instead of failing. The help-page extractor, the sample reader and the database are not implemented yet.

To check the parser against a real SDK copy, run `SE_MCP_SDK=<sdk folder> cargo test -p se-index --test idl_sdk -- --ignored --nocapture`; it prints per-file counts and never writes them anywhere.

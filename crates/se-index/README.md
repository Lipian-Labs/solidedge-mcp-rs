# se-index

The Solid Edge API index: it will parse the IDL files, help pages and samples of the user's own copy of the Solid Edge SDK into a local SQLite full-text database and answer the `se_api_*` lookup tools from it. Phase 1 in [`docs/plan.md`](../../docs/plan.md).

The SDK and the index built from it never enter this repository. Tests use hand-written synthetic fixtures under `tests/fixtures/`, each marked `SYNTHETIC FIXTURE`; tests that need the real SDK are `#[ignore]`.

## What exists

- `se_index::idl`: the IDL parser. It reads the SDK's IDL files into typed libraries, interfaces and dispinterfaces with their members in late-bound shape, coclasses, enums, typedefs and module constants, and reports what it skipped as line-numbered diagnostics instead of failing.
- `se_index::help`: the help extractor. It classifies help file names (library, type, member list, member, topic), parses each HTML help page into typed data (title, kind line, description, syntax, parameters, return text, remarks, examples, member listings, enumeration constants, structure fields, see-also links; for topic pages the body as plain text with fenced, language-tagged code), parses the table of contents (`.hhc`) into entries with depth and parent, and reads the C# and Visual Basic sample projects. Malformed pages never panic: they come back with diagnostics or as skipped with a reason, and every file is size-capped before it is read.

HTML is tokenized with [`html5gum`](https://crates.io/crates/html5gum) (MIT, no dependencies of its own); a small tolerant tree builder drops comments, where the documentation generator leaves its template directives, as well as scripts, styles and page chrome.

To run both over your own SDK copy and print counts and timings: `SE_MCP_SDK=/path/to/sdk cargo test -p se-index -- --ignored --nocapture` (without `SE_MCP_SDK` the tests look for `sdk/` at the workspace root). The counts are printed and never written anywhere.

Not there yet: the SQLite database and the queries.

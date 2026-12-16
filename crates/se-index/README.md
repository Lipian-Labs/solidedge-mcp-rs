# se-index

The Solid Edge API index: a local SQLite full-text database and the queries behind the `se_api_*` lookup tools. Phase 1 in [`docs/plan.md`](../../docs/plan.md).

Signatures come from the installed Solid Edge type libraries, read by `se_com::typelib` into this crate's `idl` model, so an installation is all that is needed; the user's own SDK copy is optional and adds help pages, samples and guides. The IDL parser here reads the SDK's IDL dumps into the same model for cross-platform tests and as the oracle for the type-library reader.

The SDK and the index built from it never enter this repository: the database is built on the user's machine and never committed or shipped. Tests use hand-written synthetic fixtures under `tests/fixtures/`, each marked `SYNTHETIC FIXTURE`; tests that need the real SDK are `#[ignore]`.

## What exists

- `se_index::idl`: the IDL parser. It reads the SDK's IDL files into typed libraries, interfaces and dispinterfaces with their members in late-bound shape, coclasses, enums, typedefs and module constants, and reports what it skipped as line-numbered diagnostics instead of failing.
- `se_index::help`: the help extractor. It classifies help file names (library, type, member list, member, topic), parses each HTML help page into typed data (title, kind line, description, syntax, parameters, return text, remarks, examples, member listings, enumeration constants, structure fields, see-also links; for topic pages the body as plain text with fenced, language-tagged code), parses the table of contents (`.hhc`) into entries with depth and parent, and reads the C# and Visual Basic sample projects. Malformed pages never panic: they come back with diagnostics or as skipped with a reason, and every file is size-capped before it is read.
- `se_index::db`: the index database. `IndexBuilder` takes already-parsed libraries (from the IDL parser, or from installed type libraries read into the same model) plus optional help pages, table of contents and samples, writes them into a temporary file in one transaction and renames it over the target on `finish`, so a failed build never leaves a half-written index; it refuses to replace a file that is not an index. `Index` opens the file read-only and answers typed queries: `search` (FTS5, exact and prefix identifier matches first, then BM25 with names weighted above prose, identifiers also findable by their CamelCase words), `type_by_name`, `member`, `enum_by_name`, `enum_value_lookup`, `topic`, `list_topics`, `sample`, `list_samples` and `stats`.
- Signatures are the source of truth; a help page only enriches the library, type or member it documents. A dispinterface and its vtable twin answer as one object, property accessors merge into one member with its access, and blank help text counts as absent. Help pages that match nothing stay searchable, flagged as help-only, and are counted in the build report. Everything works with signatures alone; `stats` then says what is missing.

HTML is tokenized with [`html5gum`](https://crates.io/crates/html5gum) (MIT, no dependencies of its own); a small tolerant tree builder drops comments, where the documentation generator leaves its template directives, as well as scripts, styles and page chrome.

SQLite comes from [`rusqlite`](https://crates.io/crates/rusqlite) (MIT) with its `bundled` feature: the SQLite amalgamation (public domain) is compiled with FTS5 by a C compiler, so no system SQLite is needed.

To run them over your own SDK copy and print counts and timings: `SE_MCP_SDK=/path/to/sdk cargo test -p se-index -- --ignored --nocapture` (without `SE_MCP_SDK` the tests look for `sdk/` at the workspace root). The `db_sdk` test builds the whole index into a scratch folder under `target/` and reports rows, matched and unmatched help pages, file size and query timings; add `--release` for release-build timings. The counts are printed and never written anywhere.

Not there yet: the command line that builds the index and the MCP tools that call the queries.

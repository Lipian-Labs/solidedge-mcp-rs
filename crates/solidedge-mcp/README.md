# solidedge-mcp

The MCP server binary, `solidedge-mcp`, over stdio, on the official [`rmcp`](https://crates.io/crates/rmcp) crate. Phase 1 in [`docs/plan.md`](../../docs/plan.md): the command line and five read-only lookup tools over the local API index built by `se-index`. Live automation and the permission modes (`SE_MCP_MODE`) come with phase 2.

## Command line

```text
solidedge-mcp index build [--install <folder>] [--sdk <folder>] [--index <file>] [--quiet]
solidedge-mcp index build --idl <folder> [--sdk <folder>] [--index <file>] [--quiet]
solidedge-mcp index stats [--index <file>]
solidedge-mcp serve [--index <file>]
```

- Exit codes: 0 success, 1 the command failed, 2 the command line was wrong.
- `index build` reads every type library of the installation (Windows; `--install`, `SE_MCP_INSTALL`, else the registry), skips and reports a library that fails to read, and fails only when none could be read. `--idl <folder>` reads `*.idl` files instead, on any platform (a developer option). `--sdk <folder>` (or `SE_MCP_SDK`) adds an already extracted help folder (`.html` pages and the `.hhc` contents file, or a folder whose `chm_extract` child holds them) and `API_Samples/Samples` next to it. The report goes to stdout, progress to stderr (`--quiet` drops it). The build is atomic: a failure leaves the previous index as it was.
- The index is `--index`, else `SE_MCP_INDEX`, else `%LOCALAPPDATA%\solidedge-mcp-rs\index.db` (elsewhere `$XDG_DATA_HOME` or `~/.local/share`).
- The index records its provenance: source kind, tool version, build time, and the full paths of the signature source, help folder and samples folder. The index is local to the user, so full paths are kept for `index stats`; the MCP tools never print them.
- `serve` writes nothing but protocol frames to stdout. It starts without an index and opens the index afresh for every tool call: on Windows a file SQLite holds open cannot be replaced, so keeping it open would make every rebuild fail while the server runs. A rebuilt index is therefore picked up without a restart.

## Tools

All five are annotated read-only, non-destructive, idempotent and closed-world. Names are case-insensitive. Every string argument is length-capped (256 bytes, 1024 for a search query) and every limit is clamped; a result is at most 24,000 characters (`render::MAX_RESULT_CHARS`), cut at a line boundary with a note on how to get the rest.

| Tool | Arguments | Returns |
|---|---|---|
| `se_api_search` | `query`, `library?`, `kinds?` (`type`, `member`, `enum`, `enum_value`, `topic`, `sample`), `limit?` (20, max 50), `offset?` | One line per hit (kind, qualified name or signature, one-line description, library), the total, a next-offset line; suggestions when nothing matches |
| `se_api_type` | `name`, `library?`, `members?` (`properties`, `methods`, `events`), `limit?` (100, max 300), `offset?` | Header (kind, library, twin names, description), then members grouped with signatures; the candidates when the name is in several libraries |
| `se_api_member` | `type`, `member`, `library?` | Signature, dispatch id, access, parameters, return type, description, remarks, examples (each cut at 4,000 characters), see-also |
| `se_api_enum` | `name?`, `value?`, `library?`, `limit?` (200, max 500) | An enumeration's values, or the constants matching a name or number across enumerations |
| `se_api_guide` | `id?`, `title?`, `parent?`, `sample?`, `limit?` (200, max 600), `offset?` | The contents, an entry's children, a topic's text with fenced code, a sample file or a project's file list |

A missing index gives a normal answer with the command that builds it. Bad input (an over-long name, nothing to look up, arguments that do not fit the schema) gives an error result and the server keeps running.

## Tests

`cargo test -p solidedge-mcp` runs everywhere: unit tests of the parser, paths and renderers, the binary's command line, and the server end to end through rmcp's client (in process and as a spawned binary whose stdout must hold only protocol frames), all on indexes built from the synthetic fixtures of `se-index`. Two `#[ignore]` tests build from the real installation and, with `SE_MCP_SDK`, an extracted help folder, then run every tool once and print counts, sizes and timings: `cargo test --release -p solidedge-mcp --test real -- --ignored --nocapture`.

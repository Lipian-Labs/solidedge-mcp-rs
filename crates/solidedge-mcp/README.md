# solidedge-mcp

The MCP server binary, `solidedge-mcp`, over stdio, on the official [`rmcp`](https://crates.io/crates/rmcp) crate. Phase 1 in [`docs/plan.md`](../../docs/plan.md): the command line, five read-only lookup tools over the local API index built by `se-index`, and two tools for the optional SDK. Live automation comes with phase 2; the permission modes (`SE_MCP_MODE`) are parsed already, because the SDK install tool is the first tool that writes.

## Command line

```text
solidedge-mcp index build [--install <folder>] [--sdk <path>] [--index <file>] [--quiet]
solidedge-mcp index build --idl <folder> [--sdk <path>] [--index <file>] [--quiet]
solidedge-mcp index stats [--index <file>]
solidedge-mcp sdk status [--sdk <path>] [--install <folder>]
solidedge-mcp sdk install <archive or folder>... [--sdk <home>] [--install <folder>] [--replace]
solidedge-mcp serve [--index <file>]
```

- Exit codes: 0 success, 1 the command failed, 2 the command line was wrong.
- `index build` reads every type library of the installation (Windows; `--install`, `SE_MCP_INSTALL`, else the registry), skips and reports a library that fails to read, and fails only when none could be read. `--idl <folder>` reads `*.idl` files instead (a developer option); the SDK lookup then uses `SE_MCP_INSTALL` but never the registry. The report goes to stdout, progress to stderr (`--quiet` drops it). The build is atomic: a failure leaves the previous index as it was.
- The SDK is found by `index build` itself, in this order: `--sdk <path>` or `SE_MCP_SDK` (the SDK home, a folder holding an `SDK` folder, the help file `sesdk.chm`, or an already extracted help folder, contents file optional; a folder named this way that holds help pages counts as extracted help even next to other parts such as `API_Samples`; naming the help file does not make the other pages in its folder help), else `<install root>\SDK` when it holds at least one part, else the per-user SDK folder (`%LOCALAPPDATA%\solidedge-mcp-rs\SDK`) when it holds at least one part, else none; `sdk status` and `se_sdk_status` use the same rule, and when both folders hold parts the installation's wins and the status says the per-user one is ignored. An explicit path that does not exist is an error (exit 1, naming the path). Each part is optional and independent:
  - the help file is decompiled with the system's `hh.exe` into the help cache (`SE_MCP_HELP_CACHE`, else `%LOCALAPPDATA%\solidedge-mcp-rs\help-cache`): about a minute the first time, cached after that. Every decompile is checked against the list of pages the help file itself holds before it is cached; `hh.exe` cannot write files whose path is longer than 257 characters, so a help cache folder with a very long path gives an incomplete decompile, which is not cached and reported with the advice to set a shorter `SE_MCP_HELP_CACHE`. An extracted help folder is used as is (and stands in when decompiling fails). A failed decompile never fails the build: the index is built without help pages and the report says why and what to do;
  - `API_Samples\Samples` (C# and Visual Basic) and `Sample_Programs` (C#, Visual Basic, classic Visual Basic and C++) are indexed as samples; sample programs have ids `programs/<project>/<path>`;
  - the report and `index stats` list the SDK parts used, the parts found but not indexed (`Advanced`), and one line per missing part saying where it belongs in the SDK home.
- `sdk status` prints the SDK home (or the places tried), each part found or missing, and the next step. The next step of `sdk status`, `sdk install` and the SDK tools names the `index build` command (and `sdk status` also the `sdk install` command) that finds the same home: with `--sdk "<path>"` or `--install "<root>"` when that flag selected it, or the bare command with `SE_MCP_SDK` / `SE_MCP_INSTALL` still set (or the flag form) when the variable did. Paths are quoted by the Windows rules (a trailing backslash is doubled before the closing quote), so the command pastes as printed. `se_sdk_status` leaves out the installation path when the SDK it reports is the per-user one. It exits 0 whenever it could report, also with nothing installed.
- `sdk install` identifies each source by its structure (the SDK archive, the sample-programs archive, an extracted folder of either, the help file), picks the home (`--sdk` or `SE_MCP_SDK`, which must name a folder here, not the help file; else `<install root>\SDK` when writable, else the per-user SDK folder, saying why and suggesting an elevated prompt for the conventional place; the per-user folder, and so `LOCALAPPDATA`, is needed only in that last case), unpacks through a staging folder with every entry checked, and prints per source what was placed, skipped (already there; `--replace` replaces), left out (`Left out (not SDK parts): ...`: top-level entries such as the SDK's readme, never written into the home) or refused. Exit 1 when any source failed; parts already placed stay, and running it again retries the failed sources. It never downloads anything.
- The index is `--index`, else `SE_MCP_INDEX`, else `%LOCALAPPDATA%\solidedge-mcp-rs\index.db`.
- The index records its provenance: source kind, tool version, build time, the full paths of the signature source, help folder, samples and sample-programs folders and SDK home, the SDK parts used and missing, the help source kind (`compiled` or `extracted`) and why help failed when it did. The index is local to the user, so full paths are kept for `index stats`; the lookup tools never print them. Schema version 2 (sample programs); an index of an older version gets the "rebuild" message.
- `serve` writes nothing but protocol frames to stdout (stderr: fatal start-up errors, and a warning when `SE_MCP_MODE` has an unknown value). It starts without an index and opens the index afresh for every tool call: on Windows a file SQLite holds open cannot be replaced, so keeping it open would make every rebuild fail while the server runs. A rebuilt index is therefore picked up without a restart.

## Permission modes

`SE_MCP_MODE` is `readonly` (the default), `engineer` or `full`, compared after trimming and ignoring case; empty counts as unset, and any other value fails closed to `readonly` with a warning on stderr. Today the mode decides one thing: `se_sdk_install` is offered only in `engineer` and `full`. In `readonly` mode it is removed from the tool router, so it is neither listed nor callable.

## Tools

The five lookup tools are annotated read-only, non-destructive, idempotent and closed-world. Names are case-insensitive. Every string argument is length-capped (256 bytes, 1024 for a search query) and every limit is clamped; a result is at most 24,000 characters (`render::MAX_RESULT_CHARS`), cut at a line boundary with a note on how to get the rest.

| Tool | Arguments | Returns |
|---|---|---|
| `se_api_search` | `query`, `library?`, `kinds?` (`type`, `member`, `enum`, `enum_value`, `topic`, `sample`), `limit?` (20, max 50), `offset?` | One line per hit (kind, qualified name or signature, one-line description, library), the total, a next-offset line; suggestions when nothing matches |
| `se_api_type` | `name`, `library?`, `members?` (`properties`, `methods`, `events`), `limit?` (100, max 300), `offset?` | Header (kind, library, twin names, description), then members grouped with signatures; the candidates when the name is in several libraries |
| `se_api_member` | `type`, `member`, `library?` | Signature, dispatch id, access, parameters, return type, description, remarks, examples (each cut at 4,000 characters), see-also |
| `se_api_enum` | `name?`, `value?`, `library?`, `limit?` (200, max 500) | An enumeration's values, or the constants matching a name or number across enumerations |
| `se_api_guide` | `id?`, `title?`, `parent?`, `sample?`, `limit?` (200, max 600), `offset?` | The contents, an entry's children, a topic's text with fenced code, a sample file, or a project's file list; with no arguments the contents plus the API sample projects and the sample programs |
| `se_sdk_status` | none | The SDK home, each part found or missing, the next step (read-only, idempotent) |
| `se_sdk_install` | `sources` (1 to 16 absolute paths), `replace?` (default false) | Per source what was placed, skipped, left out (not SDK parts) or refused; the home and why it was chosen. Only in `engineer` and `full` mode; annotated not read-only, not destructive (it replaces nothing without `replace`), not idempotent, closed-world |

The tools never print paths, with one exception: the SDK tools exist to tell the user where the SDK is, so `se_sdk_status` shows the SDK home (and the places it looked when there is none) and the part names, and `se_sdk_install` shows the home and the sources it was given. `se_sdk_install` reads only the paths it is given and writes only below the SDK home (`se_index::sdk` enforces both); it does not rebuild the index (that takes a minute and is the user's call): its answer says to run `solidedge-mcp index build`. The install runs on tokio's blocking pool: rmcp runs a synchronous tool function inline on the runtime thread, and the server's runtime has one thread, so a several-second unpack would otherwise stall every other message.

A missing index gives a normal answer with the command that builds it. Bad input (an over-long name, nothing to look up, a relative source path, arguments that do not fit the schema) gives an error result and the server keeps running.

## Tests

`cargo test -p solidedge-mcp` runs the unit tests of the parser, paths, modes and renderers, the binary's command line, the SDK commands in process (with an injected help decompiler and writability probe, on invented archives and folders written at test time), and the server end to end through rmcp's client (in process and as a spawned binary whose stdout must hold only protocol frames), all on indexes built from the synthetic fixtures of `se-index`.

Ignored tests run on real data and print counts, sizes and timings only:

- `cargo test --release -p solidedge-mcp --test real -- --ignored --nocapture` builds from the real installation and, with `SE_MCP_SDK`, an SDK copy, then runs every lookup tool once.
- `$env:SE_MCP_INSTALL = "<install root>"; $env:SE_MCP_SDK_ARCHIVES = "<folder with the two downloads>"; cargo test --release -p solidedge-mcp --test sdk_real -- --ignored --nocapture` (PowerShell) builds with the SDK found under the installation into a scratch index and help cache (cold, then warm), calls every tool once in `engineer` mode with the install tool writing a scratch home, and runs `sdk install` of the two downloads into a scratch home. Nothing is written into the installation.

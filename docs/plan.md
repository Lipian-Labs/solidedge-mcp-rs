# Plan

The public plan for solidedge-mcp-rs: what it is for, how it is built, the decisions made, and the work in phases. Each phase is one GitHub milestone and links to its heading here. Change this file in the same pull request as any decision it records.

## Goal

Let an AI client, through the Model Context Protocol, (a) look up the Siemens Solid Edge automation API accurately, from the user's own copy of the Solid Edge SDK, and (b) drive a running Solid Edge safely: read first, write only when allowed, and verify what it wrote.

## Architecture

```mermaid
flowchart LR
    client[MCP client] -- stdio --> server[solidedge-mcp]
    server --> index[se-index<br/>SQLite full-text index]
    server --> com[se-com<br/>STA worker, late-bound COM]
    com -- IDispatch --> se[Running Solid Edge]
    com -. later, fallback only .-> addin[C# add-in<br/>named pipe] --> se
    sdk[User's SDK copy] -- index build --> index
```

- **One binary.** `solidedge-mcp` speaks MCP over stdio, built on the official `rmcp` crate. Its command line is `index build`, `index stats` and `serve`.
- **Backend A (primary): pure-Rust late-bound COM.** A dedicated single-threaded-apartment (STA) thread attaches to the running `SolidEdge.Application` and calls members by name through `IDispatch`. Every COM call runs on that thread; tool handlers send it requests and wait with a timeout.
- **Backend B (fallback only, later): a C# add-in.** A thin .NET Framework 4.8 add-in loaded by Solid Edge, reached over a named pipe. It is used only where A falls short: bulk traversals that are too slow cross-process, calls that must run on Solid Edge's main thread, and events. A measured benchmark decides what routes to it (phase 5).

## Decisions

1. **The SDK and the index are never committed or redistributed.** The SDK is Siemens-owned. The repository ships the indexer; each user builds the index from their own SDK copy at `sdk/` (a folder or junction, ignored by git), `--sdk <path>` or `SE_MCP_SDK`. The index goes to `%LOCALAPPDATA%\solidedge-mcp-rs\index.db`, overridden by `SE_MCP_INDEX`. Without the SDK, member signatures can come from the type libraries Solid Edge installs (a later phase). CI refuses tracked files that could carry Siemens-owned material (`scripts/check-no-siemens.sh`).
2. **Synthetic test fixtures.** Fixtures are hand-written IDL and HTML that mimic only the shape of the real files and carry the `SYNTHETIC FIXTURE` marker. Tests that need the real SDK are `#[ignore]` and read it from the user's machine.
3. **No arbitrary code execution.** No tool runs scripts or code the client supplies; there is no "run a C# script" escape hatch. Generic `se_get` / `se_call` exist but are validated against the index and live type information and are bound by the permission mode.
4. **Permission modes** via `SE_MCP_MODE`: `readonly` (default) reads only; `engineer` may open, save, export and change properties and variables of documents the session opened; `full` adds modeling. Any unknown value fails closed to `readonly`.
5. **No panics, typed errors, checked input.** Workspace lints deny panicking shortcuts in non-test code. Outside input (SDK files, tool arguments, COM results) is validated at the boundary with size caps. `unsafe` is confined to `se-com`, module by module, each block with a `// SAFETY:` comment.
6. **Licence `MIT OR Apache-2.0`**, permissive dependencies only (`deny.toml`).
7. **Prior art.** [solidedge-mcp-server](https://github.com/1337332551-dot/solidedge-mcp-server) (C#, MIT) is a source of ideas only; no code is copied.

## Repository layout

| Path | What it holds |
|---|---|
| `crates/se-index/` | IDL parser, help-page extractor, sample reader, SQLite full-text index and its queries |
| `crates/se-com/` | STA worker, attach, late-bound get/call/put, handle table, busy retry, timeouts (Windows only) |
| `crates/solidedge-mcp/` | The binary: command line, MCP tools, permission modes, audit log |
| `addin/` | The C# add-in (phase 5; not there yet) |
| `scripts/` | Repository checks and the triage-label rules |
| `docs/` | This plan and how CI works |
| `sdk/` | The user's own SDK copy or junction; ignored by git, never committed |

## Phases

### Phase 1: API index

The IDL parser, the help-page extractor, the samples reader and the SQLite full-text database they fill. Five lookup tools: `se_api_search`, `se_api_type`, `se_api_member`, `se_api_enum`, `se_api_guide`. Command line `index build`, `index stats` and `serve`. Needs no Solid Edge, only the user's SDK copy; tested with synthetic fixtures.

### Phase 2: COM core and read-only tools

The STA worker, attaching to the running Solid Edge, late-bound get/call/put by name, the handle table, busy retry (a message filter), a timeout per call and a modal-dialog probe. Read-only tools for the connection status, documents, properties, variables, occurrences, the bill of materials, the selection and features. Generic `se_get` / `se_call`, validated against the index and live type information.

### Phase 3: Session, export and safety

Open, new, save and close, limited to documents the session opened. Export to STEP, DXF, PDF and images. The permission modes, an audit log of every write, and write-then-re-read verification.

### Phase 4: API coverage

Use the index to find members the generic path cannot reach (by-ref outputs, SAFEARRAYs, optional arguments, collections), fix their marshaling, and publish a coverage report that holds counts only, no API text.

### Phase 5: Add-in fallback

Backend B: the C# add-in and its named-pipe protocol, with an A-versus-B benchmark that decides which calls route to it.

### Phase 6: Modeling tools

Sketch, extrude, cut, revolve, hole, pattern and sheet metal, each with dry-run validation before it changes a model.

## Risks

- **Siemens-owned content leaking into the repository.** Mitigated by the ignore rules, `scripts/check-no-siemens.sh` in CI, the CodeRabbit instruction and synthetic fixtures.
- **SDK format changes between Solid Edge versions.** The parsers tolerate unknown constructs, report what they skipped, and the index records the SDK version it was built from.
- **Cross-process COM is slow for large traversals.** Measured in phase 2; the add-in fallback (phase 5) covers what is too slow.
- **Solid Edge busy or showing a modal dialog.** Busy retry, per-call timeouts and the modal-dialog probe keep a call from hanging the server.
- **Late binding misses members** (by-ref outputs, SAFEARRAYs, optional arguments). Phase 4 measures and fixes them from the index.
- **Unintended changes to models.** `readonly` by default, writes only to documents the session opened, audit log, re-read verification and dry runs.

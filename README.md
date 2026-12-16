# solidedge-mcp-rs

An open-source [Model Context Protocol](https://modelcontextprotocol.io) (MCP) server, written in Rust on the official `rmcp` crate, that lets an AI client work with Siemens Solid Edge in two ways:

- **Look up the Solid Edge automation API** from a search index built locally from your own copy of the Solid Edge SDK.
- **Drive a running Solid Edge** through late-bound COM: read documents, properties, variables, assemblies and features, and later export, edit and model.

Not affiliated with or endorsed by Siemens. See [Disclaimer](#disclaimer).

## Status

Early. The repository is a scaffold; phase 1 (the API index) is in progress. Nothing is usable yet. The plan, the decisions and the phases are in [`docs/plan.md`](docs/plan.md).

## Architecture

```
MCP client ──stdio──▶ solidedge-mcp (one binary)
                        ├─ se-index: SQLite full-text index of the API, built from your SDK copy
                        └─ se-com:   STA worker thread ──late-bound COM (IDispatch)──▶ running Solid Edge
                                       └─ later, fallback only: C# add-in over a named pipe
```

- One stdio binary, `solidedge-mcp`, with no runtime besides Solid Edge itself.
- Backend A (primary): pure-Rust late-bound COM from a dedicated single-threaded-apartment thread attached to `SolidEdge.Application`.
- Backend B (later, fallback only): a thin .NET Framework 4.8 add-in reached over a named pipe, for what A cannot do well (bulk traversals, main-thread-only calls, events). A measured benchmark decides what routes to it.
- No tool runs arbitrary code. Permission modes (`SE_MCP_MODE`): `readonly` (default), `engineer`, `full`; an unknown value falls back to `readonly`.

## The SDK is yours, not ours

The Solid Edge SDK (IDL files, help pages, samples) is Siemens-owned, so this repository never contains it or anything built from it. The repository ships the indexer; you build the index from your own SDK copy:

- Place or junction the SDK at `sdk/` in your clone (it is ignored by git), or pass `--sdk <path>`, or set `SE_MCP_SDK`.
- The index goes to `%LOCALAPPDATA%\solidedge-mcp-rs\index.db` by default; `SE_MCP_INDEX` overrides it.
- Without the SDK, a later phase reads member signatures from the type libraries Solid Edge installs.

CI refuses any tracked file that could carry Siemens-owned material (`scripts/check-no-siemens.sh`). Tests use hand-written synthetic fixtures.

## Planned tools (phase 1)

| Tool | What it returns |
|---|---|
| `se_api_search` | Ranked full-text matches across types, members, enums and guide pages |
| `se_api_type` | One interface or class: its members, base interfaces and help summary |
| `se_api_member` | One method or property: signature, parameters, return type, remarks |
| `se_api_enum` | One enumeration with its named values |
| `se_api_guide` | A programming-guide topic, with links to the related types |

Command line: `solidedge-mcp index build`, `solidedge-mcp index stats`, `solidedge-mcp serve`.

## Building

Needs the Rust toolchain pinned in `rust-toolchain.toml` (rustup installs it on first use). COM features need Windows; the other crates build anywhere.

```sh
cargo build --workspace
cargo test --workspace
```

The checks a pull request must pass are listed in [`CONTRIBUTING.md`](CONTRIBUTING.md).

## Licence

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT licence](LICENSE-MIT) at your option. Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in this work by you, as defined in the Apache-2.0 licence, shall be dual licensed as above, without any additional terms or conditions.

## Disclaimer

This project is not affiliated with, endorsed by or sponsored by Siemens. Solid Edge is a trademark or registered trademark of Siemens Industry Software Inc. or its affiliates. You need your own licensed copy of Solid Edge, and of the Solid Edge SDK to build the API index.

Prior art: [solidedge-mcp-server](https://github.com/1337332551-dot/solidedge-mcp-server) (C#, MIT) showed the idea; no code is copied from it.

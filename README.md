# solidedge-mcp-rs

An open-source [Model Context Protocol](https://modelcontextprotocol.io) (MCP) server, written in Rust on the official `rmcp` crate, that lets an AI client work with Siemens Solid Edge in two ways:

- **Look up the Solid Edge automation API** from a search index built locally from your own Solid Edge installation, optionally enriched with your own copy of the Solid Edge SDK.
- **Drive a running Solid Edge** through late-bound COM: read documents, properties, variables, assemblies and features, and later export, edit and model.

Not affiliated with or endorsed by Siemens. See [Disclaimer](#disclaimer).

## Status

Early. The repository is a scaffold; phase 1 (the API index) is in progress. Nothing is usable yet. The plan, the decisions and the phases are in [`docs/plan.md`](docs/plan.md).

## Architecture

```
MCP client ──stdio──▶ solidedge-mcp (one binary)
                        ├─ se-index: SQLite full-text index of the API, built from your installation (and optional SDK)
                        └─ se-com:   STA worker thread ──late-bound COM (IDispatch)──▶ running Solid Edge
                                       └─ later, fallback only: C# add-in over a named pipe
```

- One stdio binary, `solidedge-mcp`, with no runtime besides Solid Edge itself.
- Backend A (primary): pure-Rust late-bound COM from a dedicated single-threaded-apartment thread attached to `SolidEdge.Application`.
- Backend B (later, fallback only): a thin .NET Framework 4.8 add-in reached over a named pipe, for what A cannot do well (bulk traversals, main-thread-only calls, events). A measured benchmark decides what routes to it.
- No tool runs arbitrary code. Permission modes (`SE_MCP_MODE`): `readonly` (default), `engineer`, `full`; an unknown value falls back to `readonly`.

## Where the API data comes from

Nothing Siemens-owned is in this repository or built from it here: the index is built on your machine from your own Solid Edge files.

- **Signatures need only Solid Edge.** `index build` reads the type libraries (`.tlb` files and the DLLs that embed one) in `<Solid Edge install>\Program`, which every installation has. There is nothing to download. The installation is found from `SE_MCP_INSTALL` or `--install` (the installation root or its `Program` folder), else from the registry.
- **The SDK is optional and has one conventional home: `<Solid Edge install>\SDK`.** Solid Edge creates that folder with only a readme that points at the download. Siemens publishes two archives on its support site (a login is needed; this project never downloads or redistributes them): the SDK archive, whose top-level `SDK` folder holds the compiled help file `sesdk.chm`, `API_Samples` and `Advanced`; and the sample-programs archive, a set of project folders with no single root. They add remarks, examples and guides to the signatures. Expected layout:
  - `<Solid Edge install>\SDK\sesdk.chm`
  - `<Solid Edge install>\SDK\API_Samples\`
  - `<Solid Edge install>\SDK\Advanced\`
  - `<Solid Edge install>\SDK\Sample_Programs\` (the sample-programs archive extracted here)
- **Lookup order for the SDK:** `--sdk <path>` or `SE_MCP_SDK` (a folder in the layout above, wherever you downloaded or extracted it, or an already extracted help folder), else `<Solid Edge install>\SDK`, else none. With none, every lookup tool still works from the signatures and says that remarks, examples and guides are unavailable and how to add them.
- **Missing parts are reported, not fatal.** Each part (help file, API samples, sample programs) is detected on its own; `index build` and `index stats` list which parts were found and, for a missing one, say to place it under `<Solid Edge install>\SDK` as above, so every machine looks the same.
- **Planned (issue #14):** a command `solidedge-mcp sdk install <archive or folder>...` and a matching MCP tool will take the downloaded archives (or extracted folders) you point at, check that they look like the SDK or the sample programs, and extract them into the layout above, falling back to a per-user folder with a clear message when the installation folder is not writable. You can set the SDK up by hand, with the command, or by telling your AI client where the downloads are.
- The index goes to `%LOCALAPPDATA%\solidedge-mcp-rs\index.db` by default; `SE_MCP_INDEX` overrides it.

For contributors: the normal test suite needs no Siemens files. The real-data tests are `#[ignore]` and use Solid Edge and/or an SDK copy through `SE_MCP_INSTALL` and `SE_MCP_SDK` (or `sdk/` at the workspace root, which git ignores). CI refuses any tracked file that could carry Siemens-owned material (`scripts/check-no-siemens.sh`); tests use hand-written synthetic fixtures.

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

This project is not affiliated with, endorsed by or sponsored by Siemens. Solid Edge is a trademark or registered trademark of Siemens Industry Software Inc. or its affiliates. You need your own licensed copy of Solid Edge; the Solid Edge SDK is optional and, if you use it, must be your own copy too.

Prior art: [solidedge-mcp-server](https://github.com/1337332551-dot/solidedge-mcp-server) (C#, MIT) showed the idea; no code is copied from it.

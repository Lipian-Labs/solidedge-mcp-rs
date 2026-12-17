# Changelog

All notable changes to this project are documented in this file. The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project aims to follow [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- Repository scaffold: Cargo workspace with placeholder crates `se-index`, `se-com` and `solidedge-mcp`, workspace lints, pinned toolchain, `MIT OR Apache-2.0` licence files.
- CI with a single `ci` status gated by the `ci-approved` label, label triage, label-driven auto-merge and a follow-up CI run after label merges.
- Repository checks: SPDX headers (`scripts/check-spdx.sh`) and a guard against Siemens-owned material (`scripts/check-no-siemens.sh`).
- CodeRabbit configuration, issue forms, pull request template, `CONTRIBUTING.md`, `docs/plan.md` and `docs/ci.md`.
- `se-index`: IDL parser (`se_index::idl`) that reads the SDK's IDL files into typed libraries, interfaces, members, coclasses and enums, with line-numbered diagnostics for skipped constructs and a 64 MiB input cap.
- `se-index`: help extractor (`se_index::help`) that reads the SDK's HTML help pages, table of contents and sample projects into typed data, with size caps and diagnostics instead of panics.
- `se-index`: SQLite full-text index (`se_index::db`, `rusqlite` with bundled SQLite and FTS5): an atomic builder that merges parsed signatures with optional help pages, contents and samples, and typed read-only queries for search, types, members, enums, topics, samples and stats.
- `se-com`: type-library reader (`se_com::typelib`, Windows only) that reads the automation API from the type libraries of the local Solid Edge installation into the same model as the IDL parser, finds the installation (`SE_MCP_INSTALL` or the registry) and its libraries, including those embedded in DLLs.
- `se-com`: the type-library reader refuses oversized metadata with `TypeLibError::TooLarge` (caps on string length, types per library, members per type, parameters per member, interfaces per coclass and total string data per library, all public `MAX_*` constants), and reads a `LocalServer32` path only up to an `.exe` that ends the program token.
- `se-index`: `idl::decode_idl_bytes` exposes the decoder `parse_idl_file` uses (UTF-8, UTF-16 by byte-order mark or zero bytes, else Windows-1252).
- `se-index`: optional SDK setup (`se_index::sdk`, `zip` with deflate only): locate the SDK home and report its parts, recognise the SDK and sample-programs downloads by structure, install them through a staging folder with zip-slip, link and size checks, decompile the help file with `hh.exe` into a cached folder, and read the sample programs (`help::read_sample_programs`).
- `se-index`: the SDK setup checks a zip's end record against the entry and central-directory caps before parsing it and refuses archives whose end record is ambiguous or differs from what the zip reader opened (`SdkError::ArchiveLayout`), refuses source names reserved for its own files, refuses a home that climbs out of a missing folder, does not publish a help cache when the help file changed meanwhile (`SdkError::SourceChanged`), never opens pipes or devices, serialises help decompiles per cache folder with a lock, keeps a replaced part's backup when putting it back fails (`SdkError::RestoreFailed`), treats an unlistable home as an error, and removes staging folders a crashed install left behind.
- `solidedge-mcp`: the command line `index build` (type libraries of the installation, or `--idl` files; optional extracted SDK help folder and samples with `--sdk`), `index stats` and `serve`, with exit codes 0, 1 and 2.
- `solidedge-mcp`: an MCP server over stdio on `rmcp` with five read-only lookup tools, `se_api_search`, `se_api_type`, `se_api_member`, `se_api_enum` and `se_api_guide`, answering from the local index in compact, paged text.
- `solidedge-mcp`: `index build` finds the optional SDK by itself (`--sdk` / `SE_MCP_SDK`, else `<install root>\SDK`, else the per-user SDK folder; an explicit path that does not exist is an error), decompiles its help file into a per-user help cache (`SE_MCP_HELP_CACHE` overrides it), indexes the API samples and the sample programs, and still builds without help pages when decompiling fails; the report and `index stats` list the SDK parts used and where each missing part belongs.
- `solidedge-mcp`: `sdk status` reports where the SDK is, which parts are there and the next step; `sdk install <archive or folder>... [--sdk <home>] [--replace]` checks the SDK downloads and unpacks them into the SDK home, falling back to the per-user folder (and saying why) when the installation folder is not writable.
- `solidedge-mcp`: permission modes (`SE_MCP_MODE`: `readonly` by default, `engineer`, `full`; unknown values fail closed to `readonly`), the read-only tool `se_sdk_status`, and `se_sdk_install`, offered only in `engineer` and `full` mode.
- `se-index`: sample programs in the index (`IndexBuilder::add_sample_program`, ids `programs/<project>/<path>`, `SampleLanguage::Cpp` and `SampleLanguage::VisualBasic6`); schema version 2.
- `se-index`: a help decompile is checked against the help file's own directory of pages (`sdk::listed_pages`) before it is cached; a short output (`hh.exe` silently drops files whose path is over 257 characters) is retried or fails with `SdkError::IncompleteDecompile` and is never cached. Help caches written before this check are rebuilt once.

### Changed

- `solidedge-mcp`: `--sdk` / `SE_MCP_SDK` take any form `SdkHome::inspect` accepts (the SDK home, a folder holding it, the help file, an extracted help folder, with or without its `.hhc` contents file); `API_Samples` is read from the SDK home only, no longer from the parent of a help folder. The "no help" notes of the report and the tools now point at `solidedge-mcp sdk install`.
- SDK lookup (`index build`, `sdk status`, `se_sdk_status`): `<install root>\SDK` and the per-user SDK folder count only when they hold at least one part, so the readme-only folder Solid Edge creates no longer hides an SDK installed into the per-user folder; when both hold parts the installation's wins and `sdk status` says the per-user one is ignored. `--install Program` (a bare relative name) means the current folder.
- Sample ids are capped at one shared limit (`db::MAX_SAMPLE_ID_BYTES`, 256 bytes) used by the builder and both lookups; a sample whose id would be longer is left out and counted in the build report. A sample's line count no longer counts a final line break as an extra line.
- The help cache is reused only for the help file it was made from (its canonical path is in the marker); a moved help file is decompiled again.
- `sdk install` and `se_sdk_install` refuse an `--sdk` / `SE_MCP_SDK` setting that names a file, need `LOCALAPPDATA` only when the per-user fallback is used, serialise installs into one home with a lock file (`.se-mcp-install.lock`), and say that parts placed before a failure remain.
- `index build`: an unreadable contents file no longer stops the build (pages and samples are indexed, the report and `index stats` say why); a failed decompile is reported apart from whether extracted help stood in; with no SDK found, `index stats` repeats where the missing parts belong.
- CI installs a prebuilt `cargo-deny` binary and no longer uses the Docker-based action, whose image pull fails when the runner is rate-limited by Docker Hub.
- After a label-driven merge, a workflow closes the issues the pull request names; the bot merge leaves them open by itself.
- The project is Windows only: CI no longer builds or tests on Linux.

[Unreleased]: https://github.com/Lipian-Labs/solidedge-mcp-rs/commits/develop

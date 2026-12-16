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

### Changed

- CI installs a prebuilt `cargo-deny` binary and no longer uses the Docker-based action, whose image pull fails when the runner is rate-limited by Docker Hub.

[Unreleased]: https://github.com/Lipian-Labs/solidedge-mcp-rs/commits/develop

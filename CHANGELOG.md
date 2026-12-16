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
- `se-index`: optional SDK setup (`se_index::sdk`, `zip` with deflate only): locate the SDK home and report its parts, recognise the SDK and sample-programs downloads by structure, install them through a staging folder with zip-slip, link and size checks, decompile the help file with `hh.exe` into a cached folder, and read the sample programs (`help::read_sample_programs`).

[Unreleased]: https://github.com/Lipian-Labs/solidedge-mcp-rs/commits/develop

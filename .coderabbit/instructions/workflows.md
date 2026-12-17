---
id: workflows
name: GitHub workflows
paths:
  - ".github/workflows/**"
---

Workflows run with least privilege (`permissions: contents: read` unless a job needs more, and then only for that job), set a `timeout-minutes`, and never print secrets. CI builds and tests on Windows only (docs/plan.md, "Windows only"); clippy and the tests must keep running there, and no Linux or macOS build or test job is added. The licence, SPDX and Siemens-content checks may run on a Linux runner because they compile no Rust. A pinned tool version (the Rust toolchain) changes only on purpose, together with the file that pins it.

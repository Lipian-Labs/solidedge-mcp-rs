---
id: rust-crates
name: Rust crates
paths:
  - "crates/**/*.rs"
---

Non-test code must never panic: no `unwrap`, `expect`, `panic!`, `todo!`, `unimplemented!`, `unreachable!`, slice indexing or unchecked arithmetic (`Cargo.toml`, workspace lints). Errors are typed `Result`s that keep their cause. Outside input is validated at the boundary with size caps: IDL and HTML files read by the indexer, MCP tool arguments, and values returned by COM calls.

`unsafe` is allowed only in `crates/se-com`, only in a module that opts in with `#[allow(unsafe_code)]`, and every unsafe block carries a `// SAFETY:` comment saying why it holds. Flag `unsafe` anywhere else. Nothing writes to stdout except the MCP transport. Expected values in tests never come from the code's own output.

The project targets Windows only (docs/plan.md, "Windows only"): Solid Edge runs nowhere else, and CI builds and tests on Windows. Do not raise findings that depend on Linux or macOS behaviour (named pipes, Unix permissions, case-sensitive file names, symlink semantics), and do not ask for support or tests for other platforms.

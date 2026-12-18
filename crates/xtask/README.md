# xtask

Development commands for this repository, run as `cargo xtask <command>` from any folder of the repository's workspace (the alias is in `.cargo/config.toml`). `crates/se-index-browser` is a workspace of its own without this crate, so the alias does not work from inside it: there, use `cargo run`. It has no dependencies and is not part of the server, the installer or a release.

| Command | What it does |
| --- | --- |
| `cargo xtask browser [--index <file>]` | Builds and opens the index browser (`crates/se-index-browser`), passing its arguments on. |
| `cargo xtask help` | Shows the commands. |

## Files

| File | What it holds |
| --- | --- |
| `Cargo.toml` | The crate: a member of the repository's workspace, no dependencies. |
| `src/main.rs` | The commands. |

# xtask

Development commands for this repository, run from any folder in it as `cargo xtask <command>` (the alias is in `.cargo/config.toml`). It has no dependencies and is not part of the server, the installer or a release.

| Command | What it does |
| --- | --- |
| `cargo xtask browser [--index <file>]` | Builds and opens the index browser (`crates/se-index-browser`), passing its arguments on. |
| `cargo xtask help` | Shows the commands. |

## Files

| File | What it holds |
| --- | --- |
| `Cargo.toml` | The crate: a member of the repository's workspace, no dependencies. |
| `src/main.rs` | The commands. |

# se-index-browser

A development-only desktop window for looking at the Solid Edge API index the MCP server answers from: its libraries, types, members and enumeration values. It is not part of the server, the installer or a release, and it only reads the index.

## Run it

From anywhere else in the repository (this folder is a workspace of its own, where `cargo xtask` finds no such package):

```powershell
cargo xtask browser --index <file>
```

Or from this folder:

```powershell
cargo run -- --index <file>
```

Without `--index` it opens the file `SE_MCP_INDEX` names, else `%LOCALAPPDATA%\solidedge-mcp-rs\index.db`: the same rule as the server. When there is no index, the window says where it looked; build one with `solidedge-mcp index build` (with the same `--index <file>` when you gave the browser one).

## What it shows

- **Search box.** Narrows the list as you type, ignoring case. A type is listed when the text is in its name, in its twin's name, or in the name of one of its members, enumeration values or module constants. Types named by the text come first: the exact name, then names starting with it, then names containing it, then types found only through a member.
- **Types** (left): name, kind and library. A dispinterface and its vtable twin are one row, under the dispinterface's name.
- **Members** (right): name, kind, access, return type and signature of the chosen type, as the server's lookup tools answer: a class lists the members of its interfaces, and events are listed with the classes that fire them. For a type found only through a member, only the matching members are listed. An enumeration lists its values.
- **Parameters** (below): the chosen member's whole signature, the type that declares it, its dispatch id and accessors, and one line per parameter with type, direction, whether it is optional and its default.

Help text is not shown. Types known only from help pages are not listed.

## Why it is not a workspace member

It builds on [GPUI Kit](https://github.com/longbridge/gpui-kit) (Apache-2.0), which brings in several hundred crates. In one workspace with the server, Cargo would switch features on in the dependencies both share, which changes how the server's crate compiles (it stops passing clippy, for one). So this folder is a workspace of its own with its own `Cargo.lock`, and the repository's workspace leaves it out. CI does not build it. Check it by hand, from this folder (`cargo deny` finds the repository's `deny.toml` two folders up):

```powershell
cargo fmt --check
```

```powershell
cargo clippy --all-targets -- -D warnings
```

```powershell
cargo test
```

```powershell
cargo deny check
```

## Files

| File | What it holds |
|---|---|
| `src/main.rs` | Reads the command line, opens the index and runs the window. |
| `src/cli.rs` | The command line: `--index <file>`, `--help`. |
| `src/source.rs` | Finds the index file by the server's rule, opens it, and words the message for a missing or unusable one. |
| `src/catalog.rs` | Turns one type of the index into the rows of the member table, through `se-index`'s lookups. Draws nothing. |
| `src/scratch.rs` | A scratch folder for one test. |
| `src/ui/` | The window. See [`src/ui/README.md`](src/ui/README.md). |

The list of types comes from `Index::browse_types` in `se-index` (`crates/se-index/src/db/query/browse.rs`), added for this tool.

## Things to know

- The index path rule is repeated in `src/source.rs` rather than imported from the server's `paths.rs`, because this crate is built apart from the server. If the server's rule changes, change it here too.
- Every search and every selection queries the index on the UI thread. On a full index a search takes about 20 ms.

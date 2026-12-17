# se-com

COM access to Solid Edge. Windows only: on other platforms the crate compiles and is empty. It is the only crate where `unsafe` is allowed, module by module, each block with a `// SAFETY:` comment.

## Type-library reader (`se_com::typelib`)

Reads the Solid Edge automation API from the type libraries every installation carries in `<Solid Edge install>\Program`, into the same `se_index::idl` model the IDL parser produces, in the same logical, late-bound shape. It is the primary source of signatures, enums and one-line descriptions for the index and needs nothing but an installation; the SDK is optional enrichment.

- `find_install_dir()` finds the `Program` folder: `SE_MCP_INSTALL` (the installation root or its `Program` folder), else the registry entry of the `SolidEdge.Application` automation server (ProgID, CLSID, `LocalServer32`), which does not depend on the version. `find_install_root()` gives the folder above it, the conventional home of an optional `SDK` folder.
- `find_type_libraries(dir)` lists the `*.tlb` files that hold a type library. `find_registered_type_libraries(dir)` finds the libraries registered on the machine whose file lies in `dir`, which is how libraries embedded in DLLs are found without a list of file names. `discover_type_libraries(dir, extra)` combines both with files the caller names.
- `read_type_library(path)` loads one library with `LoadTypeLibEx(REGKIND_NONE)`, so nothing is registered, and converts every type. It initialises COM for the call on the calling thread (or uses the apartment the thread already has), so it works from any thread.

Tests: unit tests of the conversion rules run everywhere on Windows. Two `#[ignore]` tests need real data: `typelib_install` reads every library of the local installation, and `typelib_oracle` compares each library with the SDK's IDL dump of it (`SE_MCP_SDK`, or `sdk/` at the workspace root):

```sh
cargo test -p se-com -- --ignored --nocapture
```

## Later: running Solid Edge (phase 2)

A dedicated single-threaded-apartment (STA) worker attached to `SolidEdge.Application`, calls by member name through `IDispatch`, a handle table, busy retry, per-call timeouts and a modal-dialog probe. Phase 2 in [`docs/plan.md`](../../docs/plan.md); not implemented yet.

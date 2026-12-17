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

## Automation (`se_com::automation`)

Drives a running Solid Edge late-bound through `IDispatch`. Library only; the MCP tools on top of it come later in phase 2.

- **Threading rule.** A `Session` owns one dedicated worker thread in a single-threaded apartment (STA). The worker attaches, owns every COM object and makes every COM call; nothing COM-related (interfaces, `VARIANT`s, `BSTR`s) leaves it. `Session` is `Send + Sync` and cheap to clone; its methods queue a request and wait for the reply, trading only in plain values (`Value`, `Handle`, `Status`, `AutomationError`). While idle the worker waits in `MsgWaitForMultipleObjectsEx` and dispatches window messages, as an STA must; the test `idle_worker_serves_marshaled_calls` and its control `a_worker_that_does_not_pump_stalls_marshaled_calls` show why. Dropping the last clone stops the worker, which releases every object and leaves the apartment.
- **Attach, never launch.** `ActiveObject` (default `SolidEdge.Application`) attaches with `GetActiveObject`; a server that is not running is `NotRunning`. The attach step is the `Connector` trait, so tests supply other root objects. When a call reports that the server is gone (including while its result is converted), every handle and the root are dropped and the call fails with `Disconnected`. After `Disconnected` the session holds no root and no handles; it attaches again only on `attach()` or on the next request on the root (`Target::Root`). `status()` never attaches, and a request on a handle from before the disconnect is `StaleHandle` and does not attach either, so callers must get their child handles again from the root. A new attach starts a new epoch.
- **Calls.** `get`, `call` and `put` by member name on the root or a handle, with positional arguments: `get` and `call` take up to 32, `put` up to 31 indexes plus the value. Names are checked before any COM call: 1 to 128 characters, ASCII letters, digits and `_`, starting with an ASCII letter or `_`. A put whose value is an object is refused: it would need `DISPATCH_PROPERTYPUTREF`. `type_name` reads an object's type name from its type information, `None` when it has none.
- **Handles.** Objects come back as `Handle`s (session, connection epoch, slot, generation), so a released handle, one from before a reconnect or from another session is `StaleHandle`, never another object. At most 4096 live handles by default; `release` and `release_all` give objects back.
- **Timeouts.** Every request has a timeout (30 s by default, `Session::with_timeout`). A queued request whose caller gave up never runs. A running call cannot be abandoned: after it times out, new requests fail at once with `Busy` (member, running time) until it returns, and its late result is released, never added to the handle table. Up to 64 requests may queue (`QueueFull` beyond).

| `VARTYPE` | `Value` |
|---|---|
| `VT_EMPTY` / `VT_NULL` | `Empty` / `Null` |
| `VT_DISPATCH` or `VT_UNKNOWN` holding null | `Nothing` |
| `VT_BOOL` | `Bool` |
| `VT_I1`, `VT_I2`, `VT_I4`, `VT_I8`, `VT_INT`, `VT_UI1`, `VT_UI2`, `VT_UI4`, `VT_UINT`, `VT_UI8` (up to `i64::MAX`) | `Int(i64)` |
| `VT_R4`, `VT_R8` | `Float(f64)` |
| `VT_BSTR` (at most 1 Mi UTF-16 units) | `Str` |
| `VT_DATE` | `Date(OleDate)`, the OLE `f64`; `to_civil` / `from_civil` convert it |
| `VT_CY` | `Currency`, exact ten-thousandths |
| `VT_DECIMAL` | `Decimal`, exact (sign, scale, 96-bit mantissa) |
| `VT_ERROR` | `Error(scode)`; `Value::MISSING` leaves an optional argument out |
| `VT_DISPATCH`, `VT_UNKNOWN` answering `IDispatch` | `Object(Handle)` |
| `VT_ARRAY` of one dimension, of `VT_VARIANT` or of a type above (at most 65,536 elements per request or result) | `Array` |

Unsupported until phase 4, as `UnsupportedType` naming the `VARTYPE`: `VT_BYREF`, arrays of more than one dimension or of arrays, `VT_RECORD`, `VT_UNKNOWN` without `IDispatch`, and any other type.

Errors (`AutomationError`): `NotRunning`, `UnknownProgId`, `AttachFailed`, `WorkerStart`, `MemberNotFound` (`DISP_E_UNKNOWNNAME`, `DISP_E_MEMBERNOTFOUND`), `BadArgumentCount` (`DISP_E_BADPARAMCOUNT`, `DISP_E_PARAMNOTOPTIONAL`), `TypeMismatch` (`DISP_E_TYPEMISMATCH` with the argument, `DISP_E_OVERFLOW`, `DISP_E_BADVARTYPE`), `ParameterNotFound`, `Exception` (`EXCEPINFO` source, description, codes), `Disconnected` (`RPC_E_DISCONNECTED`, `CO_E_OBJNOTCONNECTED`, `RPC_E_SERVER_DIED`, `RPC_E_SERVER_DIED_DNE`, `RPC_E_CONNECTION_TERMINATED`, `CO_E_SERVER_STOPPING`, `RPC_S_SERVER_UNAVAILABLE`, `RPC_S_CALL_FAILED`, `RPC_S_CALL_FAILED_DNE`, `RPC_E_INVALID_OBJECT`), `Timeout`, `Busy`, `QueueFull` (the queue holds at most 4096), `StaleHandle`, `HandleTableFull`, `UnsupportedType`, `OutOfRange`, `TooLarge`, `InvalidName`, `TooManyArguments`, `ObjectPutRefused`, `WorkerGone` (also after the worker thread ended for any reason), and `Com` for any other `HRESULT`. `hresult()` gives the `HRESULT` behind an error where there is one, and `WorkerStart` keeps its cause (a COM error or the operating system's thread-spawn error) as its `source()`.

Tests: the unit tests drive `Scripting.Dictionary` and `Scripting.FileSystemObject` (shipped with Windows, created in-process in the tests only) and an `IDispatch` test double through the same worker, so they need no Solid Edge. One `#[ignore]` test attaches to a running Solid Edge and only reads the application's `Name` and `Version` and the number of open documents (it passes as skipped when Solid Edge is not running):

```sh
cargo test -p se-com --test automation_real -- --ignored --nocapture
```

## Later in phase 2

The busy-retry message filter (`IMessageFilter`, issue #32; the worker leaves a seam for it), the modal-dialog probe and the read-only tools. Phase 2 in [`docs/plan.md`](../../docs/plan.md).

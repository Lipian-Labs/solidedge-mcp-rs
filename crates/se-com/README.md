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
- **Busy retry.** The worker registers a COM message filter (`IMessageFilter`) right after entering its apartment and revokes it (restoring the previous one) before leaving, on every exit path. A call the server refuses with `SERVERCALL_RETRYLATER` (Solid Edge does while a modal dialog is open, among other states) is retried silently with waits from 100 ms doubling to 1 s, until the request's retry budget ends, then fails with `ServerBusy` (member, time waited, `HRESULT`). The budget is inside the request's timeout, never added to it: it ends a tenth of the timeout (at most 1 s) before the caller stops waiting, so the caller gets `ServerBusy`, not `Timeout`, and the worker is free again. `SERVERCALL_REJECTED` is not retried, and retrying stops once the caller has given up. The filter never shows the system's busy dialog: pending messages are answered "keep waiting" (`PENDINGMSG_WAITDEFPROCESS`) and calls into the worker's apartment are handled (`SERVERCALL_ISHANDLED`), so a server's nested callback cannot deadlock. A call that is accepted but does not return falls under the timeout and busy rules above.
- **Dialog probe.** At every attach the worker reads the application's `hWnd` property once (a `VT_I4` on Solid Edge 2026) and keeps it as a plain integer. `Session::dialog_state()` asks the window manager, on the calling thread and without the worker (so it answers while a call is stuck), whether that window is enabled (`None`), hung (`Hung`, from `IsHungAppWindow`), disabled behind an enabled, visible popup it owns (`Modal`, with the dialog's title, at most 256 UTF-16 units, and its window class) or disabled with no such popup (`Disabled`); otherwise `Unknown` with the reason (not attached, no `hWnd`, not read, not a window, window gone). It only reads window-manager state and sends no window a message; the title comes from `InternalGetWindowText`, which does not send `WM_GETTEXT`. Limits: a dialog owned by another top-level window reads as `Disabled`, and a modeless popup over an enabled window is not a dialog. `AutomationError::is_unresponsive()` marks the errors (`Timeout`, `Busy`, `ServerBusy`) a tool would follow with the probe.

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

Errors (`AutomationError`): `NotRunning`, `UnknownProgId`, `AttachFailed`, `WorkerStart`, `MemberNotFound` (`DISP_E_UNKNOWNNAME`, `DISP_E_MEMBERNOTFOUND`), `BadArgumentCount` (`DISP_E_BADPARAMCOUNT`, `DISP_E_PARAMNOTOPTIONAL`), `TypeMismatch` (`DISP_E_TYPEMISMATCH` with the argument, `DISP_E_OVERFLOW`, `DISP_E_BADVARTYPE`), `ParameterNotFound`, `Exception` (`EXCEPINFO` source, description, codes), `Disconnected` (`RPC_E_DISCONNECTED`, `CO_E_OBJNOTCONNECTED`, `RPC_E_SERVER_DIED`, `RPC_E_SERVER_DIED_DNE`, `RPC_E_CONNECTION_TERMINATED`, `CO_E_SERVER_STOPPING`, `RPC_S_SERVER_UNAVAILABLE`, `RPC_S_CALL_FAILED`, `RPC_S_CALL_FAILED_DNE`, `RPC_E_INVALID_OBJECT`), `Timeout`, `Busy`, `ServerBusy` (`RPC_E_CALL_REJECTED`, `RPC_E_SERVERCALL_RETRYLATER`), `QueueFull` (the queue holds at most 4096), `StaleHandle`, `HandleTableFull`, `UnsupportedType`, `OutOfRange`, `TooLarge`, `InvalidName`, `TooManyArguments`, `ObjectPutRefused`, `WorkerGone` (also after the worker thread ended for any reason), and `Com` for any other `HRESULT`. `hresult()` gives the `HRESULT` behind an error where there is one, and `WorkerStart` keeps its cause (a COM error or the operating system's thread-spawn error) as its `source()`.

Tests: the unit tests drive `Scripting.Dictionary` and `Scripting.FileSystemObject` (shipped with Windows, created in-process in the tests only) and an `IDispatch` test double through the same worker, so they need no Solid Edge. The busy retry is exercised end to end: a dictionary on a second session whose message filter refuses calls on demand, reached through a proxy, so the worker's filter really retries (a control shows the same call failing at once without a filter). The dialog probe runs against windows the tests create off screen in their own process. Two `#[ignore]` tests attach to a running Solid Edge: one only reads the application's `Name` and `Version` and the number of open documents, the other reads `hWnd` and prints the probe's answer (a dialog title only as its length). Both pass as skipped when Solid Edge is not running:

```sh
cargo test -p se-com --test automation_real -- --ignored --nocapture
```

## Later in phase 2

The read-only tools. Phase 2 in [`docs/plan.md`](../../docs/plan.md).

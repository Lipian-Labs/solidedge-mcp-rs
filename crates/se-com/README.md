# se-com

Late-bound COM access to a running Solid Edge: a dedicated single-threaded-apartment (STA) worker attached to `SolidEdge.Application`, calls by member name through `IDispatch`, a handle table, busy retry, per-call timeouts and a modal-dialog probe. Phase 2 in [`docs/plan.md`](../../docs/plan.md).

Windows only: on other platforms the crate compiles and is empty. It is the only crate where `unsafe` will be allowed, module by module, each block with a `// SAFETY:` comment.

Status: placeholder, nothing implemented yet.

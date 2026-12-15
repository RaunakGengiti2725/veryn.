# F02 Python twin

Inert input for static analysis only. Do not execute it.

Twin of `fixtures/ts/f02_reassign_invalidates`. The source is a direct Python translation that imports from absolute modules. The policy is the TypeScript fixture's translated to Python names and absolute modules (`docflow.auth`, `docflow.db`), plus one Python shared-route guard per native guard. The native guards stay so the implications validate; the shared route binds only the Python guards.

The guarded row is replaced by a second load before the update. The TypeScript original is one `StaticCandidate`. The shared route has no row loader yet, so `load_workspace` is an opaque call that may change any object the caller passed, `user` among them. Expect one `Unknown(OpaqueCall)`, no `EstablishedUnderModel` and no shared failure. The pin returns to the original's class when the shared route models loaders.

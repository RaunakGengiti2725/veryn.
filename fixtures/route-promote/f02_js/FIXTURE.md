# F02 JavaScript twin

Inert input for static analysis only. Do not execute it.

Twin of `fixtures/ts/f02_reassign_invalidates`. The source is the TypeScript source with the types stripped (a no-op here) and the relative imports kept. The policy is the TypeScript fixture's with the entrypoint file renamed, plus one JavaScript shared-route guard per native guard with the same module, name, kind and establishes. The native guards stay so the implications validate; the shared route binds only the JavaScript guards.

The guarded row is replaced by a second load before the update. The TypeScript original is one `StaticCandidate`. The shared route has no row loader yet, so `loadWorkspace` is an opaque call that may change any object the caller passed, `user` among them. Expect one `Unknown(OpaqueCall)`, no `EstablishedUnderModel` and no shared failure. The pin returns to the original's class when the shared route models loaders.

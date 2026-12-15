# F01 JavaScript twin

Inert input for static analysis only. Do not execute it.

Twin of `fixtures/ts/f01_login_vs_admin`. The source is the TypeScript source with the types stripped (a no-op here) and the relative imports kept. The policy is the TypeScript fixture's with the entrypoint file renamed, plus one JavaScript shared-route guard per native guard with the same module, name, kind and establishes. The native guards stay so the implications validate; the shared route binds only the JavaScript guards.

Only `requireLogin` runs, which does not establish update permission. Expect the same obligation classes as the TypeScript original: one `StaticCandidate`, no `EstablishedUnderModel` and no shared failure.

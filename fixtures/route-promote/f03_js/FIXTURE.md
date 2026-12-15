# F03 JavaScript twin

Inert input for static analysis only. Do not execute it.

Twin of `fixtures/ts/f03_alt_branch_join`. The source is the TypeScript source with the types stripped (a no-op here) and the relative imports kept. The policy is the TypeScript fixture's with the entrypoint file renamed, plus one JavaScript shared-route guard per native guard with the same module, name, kind and establishes. The native guards stay so the implications validate; the shared route binds only the JavaScript guards.

The TypeScript original is `EstablishedUnderModel`. Expect one obligation at `src/workspace.js:9` that never proves. Two shared-route gaps keep it Unknown: a guard defined in a JavaScript or TSX file of the analyzed project (`src/auth.js`) does not bind yet, so both guard calls are opaque, and the shared route has no row loader yet. The obligation is `Unknown(OpaqueCall)`. The pin flips to `EstablishedUnderModel` when both gaps close.

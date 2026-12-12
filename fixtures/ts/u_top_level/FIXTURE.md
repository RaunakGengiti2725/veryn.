# U top level

Inert TypeScript input for static analysis only. Do not execute it. See spec §3.3 for TypeScript semantics and §3.1 for permission evaluation.

The policy takes the principal from parameter zero. It maps PostgreSQL updates of `workspaces` to update permission on the row selected by `id`.

Expect one obligation at `src/workspace.ts:3:1` with verdict `Unknown(InterproceduralNotSupported)`. Expect neither a proof nor a missing-permission witness.

The module write has no entrypoint principal. Keep its module location.

The initial v0 reference will record the canonical report for this case after independent checks of the outcome and coverage.

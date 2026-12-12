# F02 variant loader receives principal

Inert TypeScript input for static analysis only. Do not execute it. Permission evaluation follows spec §3.1. See §12.1 for the fixture model.

The policy takes the principal from parameter zero. It maps PostgreSQL updates of `workspaces` to update permission on the row selected by `id`.

Expect one obligation at `src/workspace.ts:5:9` with verdict `Unknown(OpaqueCall)`. Expect neither a proof nor a missing-permission witness.

The helper receives user and could check access. Its call taints the principal.

Compare with `f02_variant_non_guard`.

The initial v0 reference will record the canonical report for this case after independent checks of the outcome and coverage.

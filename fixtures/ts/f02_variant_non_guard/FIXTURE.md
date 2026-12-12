# F02 variant non guard

Inert TypeScript input for static analysis only. Do not execute it. Permission evaluation follows spec §3.1. See §12.1 for the fixture model.

The policy takes the principal from parameter zero. It maps PostgreSQL updates of `workspaces` to update permission on the row selected by `id`.

Expect one obligation at `src/workspace.ts:5:9` with verdict `StaticCandidate`. Require a path witness to the write.

The helper is a pure non-guard. The straight path has no permission for its result.

Compare with `f02_variant_loader_receives_principal`.

The initial v0 reference will record the canonical report for this case after independent checks of the outcome and coverage.

## Report version

IR version 1 adds separate normal and exceptional exits for calls and awaits.
The IR version is part of the analysis inputs, so the input digest and any
evidence IDs derived from it change. The expected findings stay the same.

IR version 2 lets calls and awaits in one region share an exceptional exit.
The new version changes the input digest and any evidence IDs derived from it.
The expected findings stay the same.

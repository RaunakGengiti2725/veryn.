# F02 reassign invalidates

Inert TypeScript input for static analysis only. Do not execute it. Permission evaluation follows spec §3.1. See §12.1 for the fixture model.

The policy takes the principal from parameter zero. It maps PostgreSQL updates of `workspaces` to update permission on the row selected by `id`. Awaited guards behave as declared. Property reads are pure, guards stay unchanged and parameters start unescaped. The awaited loader equates the returned row’s ID with its input key.

Expect one obligation at `src/workspace.ts:8:9` with verdict `StaticCandidate`. Require a path witness to the write.

The guard covers the first row. The policy invalidates WorkspaceAdmin across the second await. Reassignment also changes the target to the second row, so the straight path lacks permission for the new ws.

The initial v0 reference will record the canonical report for this case after independent checks of the outcome and coverage.

## Report version

IR version 1 adds separate normal and exceptional exits for calls and awaits.
The IR version is part of the analysis inputs, so the input digest and any
evidence IDs derived from it change. The expected findings stay the same.

IR version 2 lets calls and awaits in one region share an exceptional exit.
The new version changes the input digest and any evidence IDs derived from it.
The expected findings stay the same.

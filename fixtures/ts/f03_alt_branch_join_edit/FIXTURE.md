# F03 alt branch join edit

Inert TypeScript input for static analysis only. Do not execute it. Permission evaluation follows spec §3.1. See §12.1 for the fixture model.

The policy takes the principal from parameter zero. It maps PostgreSQL updates of `workspaces` to update permission on the row selected by `id`. Awaited guards behave as declared. Property reads are pure, guards stay unchanged and parameters start unescaped. The awaited loader equates the returned row’s ID with its input key.

Expect one obligation at `src/workspace.ts:10:9` with verdict `EstablishedUnderModel`. Require assumptions A1–A4 and no path witness.

Both branches establish update permission for ws. Keep both ServiceWrite and WorkspaceAdmin origins at the join. The unrelated edit shifts the sink by one line and changes the snapshot while preserving the single obligation ID.

Compare with `f03_twin`.

The initial v0 reference will record the canonical report for this case after independent checks of the outcome and coverage.

## Report version

IR version 1 adds separate normal and exceptional exits for calls and awaits.
The IR version is part of the analysis inputs, so the input digest and any
evidence IDs derived from it change. The expected findings stay the same.

IR version 2 lets calls and awaits in one region share an exceptional exit.
The new version changes the input digest and any evidence IDs derived from it.
The expected findings stay the same.

# F06 rebind cold v1

Inert TypeScript input for static analysis only. Do not execute it. Permission evaluation follows spec §3.1. See §12.1 for the fixture model.

The policy takes the principal from parameter zero. It maps PostgreSQL updates of `workspaces` to update permission on the row selected by `id`. The handler loads the row through a declared loader before the check, so the checked object comes from that loader and not from a parameter. Awaited guards behave as declared. Property reads are pure, guards stay unchanged and parameters start unescaped.

Expect one obligation at `src/workspace.ts:6:9` with verdict `EstablishedUnderModel`. Require assumptions A1–A4 and no path witness.

The admin import establishes WorkspaceAdmin and hence update permission for ws. Only the import path changes. Both versions call check with the same arguments and perform the same write.

Compare with `f06_rebind_cold_v2`.

The initial v0 reference will record the canonical report for this case after independent checks of the outcome and coverage.

## Report version

IR version 1 adds separate normal and exceptional exits for calls and awaits.
The IR version is part of the analysis inputs, so the input digest and any
evidence IDs derived from it change. The expected findings stay the same.

IR version 2 lets calls and awaits in one region share an exceptional exit.
The new version changes the input digest and any evidence IDs derived from it.
The expected findings stay the same.

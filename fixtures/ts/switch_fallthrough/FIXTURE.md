# Switch fallthrough

This inert fixture tests path-sensitive permission evaluation under spec §3.1 and the paired fixture model in §12.1. Do not execute the source.

Expect one `EstablishedUnderModel` at `src/workspace.ts:10:13` for `saveWorkspace` in `updateWorkspace`. Matching 1 checks the workspace at `7:13` before falling through. Direct entry evaluates the guard at `9:16` in the second case expression.

The policy takes `user#0` from parameter zero and requires update permission on `ws#0`. The model assumes that awaited guards follow the policy, property reads are pure, the policy covers the entry point and guards remain unchanged. Expect complete proof coverage with the guard origins above and assumptions A1–A4.

The analyzer preserves both branches of each case comparison without modeling equality. Expect two `UnsupportedConstruct` entries at `6:10` and `9:10`. They give `updateWorkspace` partial coverage. The guard calls and save remain modeled, so the sink has no unknown cause. Both helper functions have complete coverage.

Compare [switch_fallthrough_twin](../switch_fallthrough_twin/FIXTURE.md). The first v0 reference will record this verdict, its evidence and coverage after independent checks.

## Report version

IR version 1 adds separate normal and exceptional exits for calls and awaits.
The IR version is part of the analysis inputs, so the input digest and any
evidence IDs derived from it change. The expected findings stay the same.

IR version 2 lets calls and awaits in one region share an exceptional exit.
The new version changes the input digest and any evidence IDs derived from it.
The expected findings stay the same.

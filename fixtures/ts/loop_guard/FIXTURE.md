# Loop guard

This inert fixture tests path-sensitive permission evaluation under spec §3.1 and the paired fixture model in §12.1. Do not execute the source.

Expect one `EstablishedUnderModel` at `src/workspace.ts:8:11` for `saveWorkspace` in `updateWorkspace`. The guard at `5:9` checks `other` before entry. Every iteration assigns that value to `ws` before saving. Zero iterations skip the sink.

The policy takes `user#0` from parameter zero and requires update permission on `other#0`. The model assumes that awaited guards follow the policy, property reads are pure, the policy covers the entry point and guards remain unchanged. Expect complete proof coverage with the guard origins above and assumptions A1–A4.

All three functions have complete coverage. Expect no unknowns.

Compare [loop_guard_twin](../loop_guard_twin/FIXTURE.md). The first v0 reference will record this verdict, its evidence and coverage after independent checks.

## Report version

IR version 1 adds separate normal and exceptional exits for calls and awaits.
The IR version is part of the analysis inputs, so the input digest and any
evidence IDs derived from it change. The expected findings stay the same.

IR version 2 lets calls and awaits in one region share an exceptional exit.
The new version changes the input digest and any evidence IDs derived from it.
The expected findings stay the same.

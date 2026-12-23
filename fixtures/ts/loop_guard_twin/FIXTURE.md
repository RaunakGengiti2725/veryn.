# Loop guard twin

This inert fixture tests path-sensitive permission evaluation under spec §3.1 and the paired fixture model in §12.1. Do not execute the source.

Expect one `StaticCandidate` at `src/workspace.ts:10:11` for `saveWorkspace` in `updateWorkspace`. The true edge at `8:10` reaches a save after replacing `ws` with `other`. The guard at `7:9` covers only the original `ws#0`.

The handler loads both rows through a declared loader before the check, so the checked object comes from that loader and not from a parameter. The policy takes `user#0` from parameter zero and requires update permission on `other#0`. The model assumes that awaited guards follow the policy, property reads are pure, the policy covers the entry point and guards remain unchanged. The witness must take the true edge at `8:10` and find no derivation for `other#0` at `10:11`. Expect no proof origins or evidence assumptions.

All four functions have complete coverage. Expect no unknowns.

Compare [loop_guard](../loop_guard/FIXTURE.md). The first v0 reference will record this verdict, its evidence and coverage after independent checks.

## Report version

IR version 1 adds separate normal and exceptional exits for calls and awaits.
The IR version is part of the analysis inputs, so the input digest and any
evidence IDs derived from it change. The expected findings stay the same.

IR version 2 lets calls and awaits in one region share an exceptional exit.
The new version changes the input digest and any evidence IDs derived from it.
The expected findings stay the same.

# Label exit

This inert fixture tests path-sensitive permission evaluation under spec §3.1 and the paired fixture model in §12.1. Do not execute the source.

Expect one `EstablishedUnderModel` at `src/workspace.ts:13:9` for `saveWorkspace` in `updateWorkspace`. The named break follows the guard at `8:13`. Normal exit follows the guard at `11:11`.

The handler loads the row through a declared loader before the check, so the checked object comes from that loader and not from a parameter. The policy takes `user#0` from parameter zero and requires update permission on `ws#0`. The model assumes that awaited guards follow the policy, property reads are pure, the policy covers the entry point and guards remain unchanged. Expect complete proof coverage with the guard origins above and assumptions A1–A4.

All four functions have complete coverage. Expect no unknowns.

Compare [label_exit_twin](../label_exit_twin/FIXTURE.md). The first v0 reference will record this verdict, its evidence and coverage after independent checks.

## Report version

IR version 1 adds separate normal and exceptional exits for calls and awaits.
The IR version is part of the analysis inputs, so the input digest and any
evidence IDs derived from it change. The expected findings stay the same.

IR version 2 lets calls and awaits in one region share an exceptional exit.
The new version changes the input digest and any evidence IDs derived from it.
The expected findings stay the same.

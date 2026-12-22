# Label exit twin

This inert fixture tests path-sensitive permission evaluation under spec §3.1 and the paired fixture model in §12.1. Do not execute the source.

Expect one `StaticCandidate` at `src/workspace.ts:12:9` for `saveWorkspace` in `updateWorkspace`. The true edge at `7:9` takes the named break past the only guard at `10:11`.

The handler loads the row through a declared loader before the check, so the checked object comes from that loader and not from a parameter. The policy takes `user#0` from parameter zero and requires update permission on `ws#0`. The model assumes that awaited guards follow the policy, property reads are pure, the policy covers the entry point and guards remain unchanged. The witness must take the true edge at `7:9` and find no derivation for `ws#0` at `12:9`. Expect no proof origins or evidence assumptions.

All four functions have complete coverage. Expect no unknowns.

Compare [label_exit](../label_exit/FIXTURE.md). The first v0 reference will record this verdict, its evidence and coverage after independent checks.

## Report version

IR version 1 adds separate normal and exceptional exits for calls and awaits.
The IR version is part of the analysis inputs, so the input digest and any
evidence IDs derived from it change. The expected findings stay the same.

IR version 2 lets calls and awaits in one region share an exceptional exit.
The new version changes the input digest and any evidence IDs derived from it.
The expected findings stay the same.

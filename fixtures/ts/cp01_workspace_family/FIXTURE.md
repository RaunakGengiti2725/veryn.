# Workspace update permissions

These synthetic TypeScript files are inert analysis inputs. Never execute them.
The family exercises path-sensitive permission evaluation (spec §3.1).
Each entrypoint takes its principal from parameter zero. Each call to
`saveWorkspace` requires `Allowed(user, update, resource)` for its first
argument. The policy declares this sink directly.

## Expected obligations

| Entrypoint | Verdict | Reason |
| --- | --- | --- |
| `renameDynamic` | `Unknown(DynamicCall)` | The computed call `checks[kind](user, ws)` taints both values and leaves coverage partial. |
| `renameJoin` | `EstablishedUnderModel` | Both branches imply the same update permission for `ws#0`, so the join retains it with both guard origins. |
| `renameWrongResource` | `StaticCandidate` | The straight-line path writes `other#0`. The admin guard covers only `ws#0`, and neither pure load taints the path. |

## Assumptions

The policy covers these entrypoints and takes precedence over the empty
guard bodies. Guards behave as declared and are never monkeypatched.
Successful completion of each awaited guard establishes its predicate.
Both `ServiceWrite` and `WorkspaceAdmin` imply update permission for the
same principal and resource. Property reads are pure. The policy declares
`loadWorkspace` as a loader: it returns the `workspaces` row whose key is its
first argument. The model treats distinct load results as separate
values, assumes parameters have not escaped at entry, and preserves these
facts across suspension.

## In-test twins

Apply each edit separately to a copy of `src/workspace.ts`. Keep the
handwritten `expected.summary` unchanged.

- Negative twin for `renameJoin` — remove the guard in the `else` branch.
  Expect `StaticCandidate` with a witness through that unguarded branch.
- In `renameDynamic`, replace `checks[kind]` with `checks.admin`.
  The field read is supported, so coverage becomes `Complete`. No rule
  matches the call receiving both values, so expect `Unknown(OpaqueCall)`.

## JSON baseline

`expected.json` records the first canonical pretty `veryn.analysis/0`
report for this family. It fixes the field order, input digest and computed
evidence identities for the verdicts above. The handwritten summary stays
the independent reference for the human-readable output.

Before recording the baseline, the checkpoint test checks all three
verdicts, their supporting evidence and source locations, the coverage
inventory, the exact summary bytes and both in-test twins. It compares the
compact report with the pretty report after removing only whitespace
outside strings. Ordinary runs require the recorded file and never write it.

## Report version

IR version 1 adds separate normal and exceptional exits for calls and awaits.
The IR version is part of the analysis inputs, so the input digest and any
evidence IDs derived from it change. The expected findings stay the same.

IR version 2 lets calls and awaits in one region share an exceptional exit.
The new version changes the input digest and any evidence IDs derived from it.
The expected findings stay the same.

# Walk through the README demo

The demo on the front page compares two small TypeScript projects that differ
by one edit. This page explains how to rerun it and what each line of the
output means. [diff.md](diff.md) is the full reference for `veryn diff`.

## The two directories

`fixtures/ts/f03_alt_branch_join` is the base and `fixtures/ts/f03_twin` is the
head. Each holds the same `policy.toml`, `src/auth.ts` and `src/db.ts`. Only
`src/workspace.ts` differs: in the head, the `else` branch of
`updateWorkspace` calls `requireLogin(user)` where the base calls
`requireWorkspaceAdmin(user, ws)`, and the import line names `requireLogin`.

The policy states, in plain terms:

- `updateWorkspace` in `src/workspace.ts` is an entry point, and its first
  parameter is the acting user.
- `requireServiceWrite(user, ws)` establishes `ServiceWrite(user, ws)`, and
  `requireWorkspaceAdmin(user, ws)` establishes `WorkspaceAdmin(user, ws)`.
  Either one implies `Allowed(user, 'update', ws)`.
- `requireLogin(user)` establishes only `Authenticated(user)`, which implies
  nothing about any workspace.
- `db.loadWorkspace(id)` loads a row of the `workspaces` table keyed by its
  argument.
- `db.query(sql, params)` is a sensitive call. For an `UPDATE` on
  `workspaces`, it needs `Allowed(user, 'update', <row id>)`.

`expected.json` and `FIXTURE.md` in each directory are test oracles and notes.
veryn. lists them as non-source files and does not analyze them.

## Rerun it

Build `veryn` as described in [install.md](install.md), then run, from the
checkout root:

```sh
veryn diff fixtures/ts/f03_alt_branch_join fixtures/ts/f03_twin
echo "exit status: $?"
```

If `veryn` is not on your `PATH`, use the built executable directly, for example
`target/debug/veryn`. Add `--format json --pretty` for the full record of both
sides, including input digests and each side's Unknown causes. The JSON bytes
are the same for every `--threads` value and every run.

To look at one side on its own, run `veryn analyze fixtures/ts/f03_twin`. Its
summary shows the `StaticCandidate`, the path that reaches the call through the
`else` branch (`branch false` at line 7) and what is missing.

## Read the output line by line

`veryn. diff v0: comparison of two cold analyses, not a relational proof`
states what the command is. Each directory was analyzed separately and from
scratch. veryn. did not reason about the two versions together, so it makes no
claim about how the head behaves relative to the base.

`comparable=true complete=false policy_changed=false` summarizes the two sides.
They are comparable because both have a deep analysis. They use the same policy
file. They are not complete; the next two lines say why.

`incomplete base: ...` and `incomplete head: ...` list the reasons for each
side. Here the deep TypeScript analysis and the syntax inventory do not record the
same definitions for the two methods of `db` in `src/db.ts`. The report records
the gap on that file (`file_causes`, cause `DefinitionSpanGap`), marks
the enumeration incomplete and treats its counts as lower bounds. This does not
change the finding below; it is reported so that a reader does not mistake the
counts for a full inventory.

`language="typescript" counted, not compared: ...` appears because veryn.
could not finish enumerating TypeScript on either side. The file and sink
counts for each side are lower bounds. The comparison does not use these
counts, so they change neither the finding nor the exit status.

`removed=0 added=0 lost=1 gained=0 new_unknown=0 changed=0 unchanged=0` counts
the obligations in each class. There is one obligation: the requirement at the
`db.query` call.

`lost src/workspace.ts:9:9 query EstablishedUnderModel -> StaticCandidate missing: no derivation for ws#0.id@0`
is the finding. The obligation at line 9, column 9 (the `db.query` call) was
`EstablishedUnderModel` in the base and is `StaticCandidate` in the head.

- `EstablishedUnderModel` means that every path from the entry point to the
  call establishes the requirement, within the model: the policy and the subset
  of TypeScript that veryn. analyzes. In the base, the `if` branch runs
  `requireServiceWrite` and the `else` branch runs `requireWorkspaceAdmin`, and
  both imply `Allowed(user, 'update', ws)`.
- `StaticCandidate` means veryn. found a path, within its model, on which no
  step establishes the requirement. In the head, the `else` branch runs only
  `requireLogin(user)`.
- `missing: no derivation for ws#0.id@0` names the part that nothing on that
  path derives: permission over the loaded workspace row, identified by its
  `id`.

A `StaticCandidate` is a candidate for review, not a confirmed defect: the model may be missing a fact that the real program has, and veryn. did not run the code. It is a reason to look at the change.

`needs attention: attention_items=1 complete=false comparable=true policy_changed=false`
ends the summary. The comparison needs attention because of the lost
obligation and because both sides are incomplete.

## Exit status

The command exits with status `3`: something needs attention. Status `0`
requires both sides to be comparable and complete, the same policy on both
sides, and no attention items. In that case only, the summary ends with
`no lost protections and no new unknowns between these two cold analyses`.
If a write had no established check on either side, the last line says instead
that the comparison cannot tell whether that write lost a check
([details](diff.md#summary)).
Status `1` is an I/O or analysis error and `64` a usage error; neither writes
anything to stdout.

## Unknown is never a pass

If veryn. cannot decide an obligation, for example because a call is dynamic,
it reports `Unknown` with its causes. A side without a policy, or a language
with no deep analysis yet, cannot be compared obligation by obligation; the
summary then shows each side's syntax sink count labeled
`Unknown(UnsupportedLanguage)` and the command exits `3`. A change that turns a
decided obligation into `Unknown` is `new_unknown` or `lost`, and it needs
attention.

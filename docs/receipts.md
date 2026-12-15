# Read a saved analysis

Use `veryn receipts` to see which findings share a state, action and callee.
Use `veryn explain` to inspect the evidence for one obligation. Both commands
read a compact or pretty `veryn.analysis/0` JSON file. They neither rerun
analysis nor change the report.
The text views escape control characters, Unicode line separators and bidirectional formatting marks so report values stay on their original lines.

From the repository root, try the workspace fixture:

```sh
veryn analyze fixtures/ts/cp01_workspace_family --format json > report.json
veryn receipts report.json
veryn explain report.json b3:0eff03c9
```

The first group points to `renameWrongResource`. The example ID selects a
different obligation, `renameDynamic`, whose state is `Unknown:DynamicCall`.
Find IDs in the report's `obligations` array. Supply a full ID or a unique
prefix with at least eight characters after `b3:`. If the prefix matches
several obligations, use more characters. The explanation includes the state,
one `cause:` line with the meaning of each Unknown cause, requirement, stable
requirement, slice root, site, evidence IDs, classes, checkers, taints and a closing fix hint.

## Read the group counts

`veryn receipts report.json` shows up to seven groups and three example sites
per group. Use `veryn receipts report.json --max-groups 20` to see more.
The limit accepts integers from 1 through 50. For larger reports, read the
JSON to see every obligation.

Unrecognized states come first, followed by reproduced regressions, reproduced
violations, conflicts, static candidates, unknowns and unresolved obligations.
Only `EstablishedUnderModel` and `BoundedCheckCompleted` count as passing
for this display. They come last. A bounded check covers only its stated
bounds. Within a severity level, larger groups come first.

The overflow line counts hidden groups, their obligations and how many of
those obligations are not passing. Check the coverage line even when the
report has zero obligations. Skipped files, unmodeled sinks, unknown
functions, incomplete functions and unknown sites can leave work outside the
groups. The `function(s) not complete` count includes every entry in
`functions` whose coverage is not `Complete`, even if the entry has no
coverage label. This count is separate from `coverage.unknown_functions`.

After the groups, `unknown causes in the groups above:` lists each Unknown
cause of a shown group once, in byte order, with its meaning from
[report-format.md](report-format.md#unknown-causes). Causes of hidden groups
are not listed. A cause that this version of veryn does not recognize is still
listed, marked `(unrecognized cause; no meaning recorded)`.

## Inspect witness detail

Use `veryn witness <report.json> <obligation-id-or-prefix> [--format text|json]`
to print the per-evidence witness fields for one obligation: path witness steps
(numbered in report order from entry to sink), fact origins, near misses,
unknown causes and reproduction metadata. Absent or empty fields print
`none recorded`, except that an `Unknown` evidence item with empty or missing
`unknown_causes` is rejected as a malformed report. Use `--format json` to
retrieve the obligation's `state` and `evidence` values copied verbatim from
the report file alongside a `source_note`. Exit `0` means the lookup succeeded,
even on an `EstablishedUnderModel` obligation; it is not a pass signal from
this command.

## Read the fix hint

`veryn explain` suggests a check only for `StaticCandidate`,
`ReproducedRegression` and `ReproducedViolation`. The hint restates fields
from the saved report, including any near misses and the first recorded path.
It displays report values as escaped, quoted strings. `Unknown` never gets
a suggestion. Read the cause lines instead.

The hint is advisory, never a pass. Rerun `veryn analyze` after a change
to see the new verdict.

## Exit codes

- `0`: The command displayed the report or obligation. This does not mean
  that all checks passed.
- `2`: Check the file, report schema, required fields or obligation ID.
  Project reports (`veryn.analysis/1`) are not supported.
- `64`: Check the command arguments and `--max-groups` range.

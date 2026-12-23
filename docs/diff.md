# Compare two cold analyses

```text
veryn diff <base-dir> <head-dir> [--format <summary|json>] [--pretty] [--threads <n>] [--before-out <path>] [--after-out <path>]
```

`veryn diff` runs the same cold analysis as `veryn analyze <dir>` on each
directory, independently, and compares the deep obligations of the two
reports. It reads no Git history. Point it at two checkouts, for example a
copy of the tree before an edit and the tree after it.

Use `--before-out` to save the base report, `--after-out` to save the head
report, or both with different paths. Each file contains the compact JSON
that `veryn analyze <dir> --format json` would print. `--format` and
`--pretty` affect only the comparison on stdout.

After both analyses finish, `veryn diff` builds the comparison, writes the
base report first and the head report second, then prints the comparison.
If a write fails, the command exits with status 1 and prints nothing on
stdout. If the head write fails, the base file may remain.

This is a comparison of two cold analyses. It is not a relational proof that
the head behaves like the base. Missing data never makes a change look fine.

## Classes

Obligations are matched by their `id`, which is derived from the obligation's
content. Line numbers and callee hints are not used for matching, so an
obligation whose site moved keeps its identity, and two different obligations
on the same callee stay apart. Every id from either side gets exactly one
class. The first matching rule wins:

| Class | Rule | Needs attention |
|---|---|---|
| `removed` | in base, not in head | always |
| `added` | in head only | unless head is `EstablishedUnderModel` |
| `lost` | base `EstablishedUnderModel`, head anything else | always |
| `gained` | head `EstablishedUnderModel`, base anything else | no |
| `new_unknown` | head `Unknown`, base neither `Unknown` nor `EstablishedUnderModel` | always |
| `changed` | any other state change, including different Unknown causes | only from `Unknown` to `StaticCandidate` |
| `unchanged` | same state | no |

A lost obligation whose head is `Unknown` stays `lost` and keeps its head
causes.

The classes compare states, not the checks behind them. If a write is on both
sides and was `EstablishedUnderModel` on neither, the change can have removed
one more check of it, also if the entry needs no attention. The
[summary](#summary) says how many of these writes there are.

## Completeness

A side is incomplete when any of these hold. JSON lists the reasons under
`incomplete`, and the summary prints them:

- `no_policy`, `no_deep_analysis`
- `enumeration_incomplete`, `lower_bound`, `unmatched_policy_entries` (a policy sink entry matched no call),
  `possible_sinks` (a call that may be a sink was not checked)
- `files_not_indexed`, `file_causes`, `file_enumeration_incomplete`, `parse_error`
- `unanalyzed_sink_sites`, `syntax_sinks`, `dynamic_calls`, `unmatched_calls`
- `skipped_files`, `unmodeled_sinks`, `unknown_functions`, `analysis_unknowns`,
  `functions_not_complete`
- `duplicate_obligation_id`

Excluded directories (`.git`, `node_modules`, `.venv`, `venv`, `__pycache__`, `target`) alone do not make a comparison incomplete; `veryn analyze --coverage` (summary, GCC, JSON, SARIF) and `veryn analyze --stats-out <path>` list them.

The two sides are `comparable` only when each has at least one deep report
from the TypeScript analysis or the shared route (JavaScript, TSX, Python).
A shared file that failed analysis contributes no report. Another file can
still make that side comparable, but `shared_route_failure` keeps it incomplete.
If either side has no deep report, the summary prints each side's syntax sink
count labeled `Unknown(UnsupportedLanguage)` and no class counts.

The direct text summary also lists languages with unanalyzed sink sites,
syntax sinks or incomplete enumeration on either side, in language order.
The summary labels these sites **counted, not compared**. They do not
classify changes to protections. Each side shows files, unanalyzed sink sites, syntax sinks
and whether enumeration finished. `missing` means that side has no row for
the language. Syntax sinks are matched to files by exact path. If a path
has no file row, the summary reports it separately without guessing a
language. Saved comparisons contain only the aggregate counts.

## Exit status

Exit 0 does not say that every write is protected or was judged. A write
that is `StaticCandidate` on both sides does not change the exit status.

| Code | Meaning |
|---|---|
| 0 | both sides comparable and complete, analyzed under the same policy, and nothing needs attention |
| 3 | an attention item (including `Unknown` to `StaticCandidate`), an incomplete side, a changed policy, or a side that is not comparable |
| 1 | an I/O or analysis error; nothing is written to stdout |
| 64 | usage error; nothing is written to stdout |

## Summary

The first line is always
`veryn. diff v0: comparison of two cold analyses, not a relational proof`.
Then come the flags, the policy line and gained entries when the policy changed
(see below), any incompleteness reasons, the count of each class and one line
per attention item:

```text
lost src/workspace.ts:9:9 query EstablishedUnderModel -> StaticCandidate missing: no derivation for ws#0.id@0
```

A `changed` line names the write when the base was `Unknown` and the head is
`StaticCandidate`. The base established no protection, so the line makes no
claim of a loss. A change in Unknown causes alone stays out of this list.

The location is the head site, or the base site for a removed obligation.
Unknown head causes follow in brackets. For a `StaticCandidate` head, the text
after `missing:` is the report's own explanation of what was not established.
Only exit 0 ends with
`no lost protections and no new unknowns between these two cold analyses`.
If a write had no established check on either side, the summary does not say
that. Its last line is then, for example, `2 writes had no established check
on either side, this comparison cannot say if one of them lost a check`.
If something needs attention, a side is incomplete or the policy changed, that
result stays and the sentence follows it.

## JSON

For a `changed` entry, `attention` is true only for `Unknown` to `StaticCandidate`.
Regenerate older diffs that mark this transition false before running
`comment`, `review` or `shadow`.

`--format json` writes schema `veryn.diff/0` with the canonical writer.
`--pretty` adds indentation. The header holds `comparison`, `comparable`,
`complete`, `policy_changed`, `policy_attention` and the attention count.
`policy_attention` always equals `policy_changed`; it is a separate field so a
consumer that checks only attention fields still sees the policy condition, and
the `attention` count stays a count of entries. An `attention` count of zero
alone does not mean clean: the clean condition is exit 0, which is the same as
`comparable` and `complete` true, `policy_attention` false and `attention` 0. Each side records its
input digests (`project_digest`, `policy_digest`, `policy_version`,
`snapshot`), whether it has a policy (`policy_present`) and a deep report
(`deep_analysis`), whether it is `complete` and the reasons if not, its number
of compared `obligations` and its sink counts (`sink_sites`, `syntax_sinks`
and `unanalyzed_sink_sites`). Entries are ordered
by class in the table order, then by id. Each entry carries `id`, `class`,
`attention`, `callee_hint`, `requirement` (`pred`, `principal`, `action` and
`resource`) and two sides (`base` and `head`), each with the state, Unknown
causes, site, slice root and missing explanation. The slice
root is the obligation's `slice_root` from the analysis report (`repo_path`,
`qualified_symbol` and `disambiguator`); it says which function the obligation
belongs to and is never used for matching. For a shared sink that the analysis
could not match, `requirement` and `slice` are null. The bytes are the same
for every `--threads` value and every run.

The JSON has no field for the writes without an established check on either
side. They are the entries that have a state on both sides and
`EstablishedUnderModel` on neither. The clean condition above does not count
them.

`policy_changed` is true when the policy presence, file digest or policy
version differs between the sides.

A changed policy always needs attention, so it always exits 3. Each side is
judged under its own policy, so a weakened head policy (for example, one that
declares a logging call as a guard) could otherwise make a lost protection read
as a gain. When the policy changed, the summary prints
`policy changed: base and head were analyzed under different policies` right
after the flags line, followed by one line per gained entry in the attention
line format, and never prints the success sentence.

## Limits

- Each tree is captured and analyzed cold on its own. No result is cached or reused between them.
- `veryn diff` has no Git integration. Check out each revision into its own directory.
- Only deep obligations are compared. Syntax-only languages are reported as
  counts, not matched sink by sink.

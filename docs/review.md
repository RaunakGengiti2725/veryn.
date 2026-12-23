# Prepare an agent brief

Turn a saved [comparison](diff.md) into a review brief for your coding agent.
The command reads one `veryn.diff/0` file. It runs no analysis, calls no
model and makes no network requests.

```sh
veryn diff base head --format json > diff.json
veryn review --for-agent diff.json
veryn review --for-agent diff.json --format json --max-entries 10
```

The first command can exit 3 and still produce a valid comparison. The
review command exits 0 when it renders the brief, even if the comparison
needs attention. It exits 64 for usage errors and 65 for unreadable or
invalid input, inconsistent recorded totals (`attention` disagrees with
the entries or `policy_attention` differs from `policy_changed`), or
comparison text that alone exceeds the 32,000-byte Markdown budget.
Both errors leave standard output empty.

Read the verdict before the lists. A policy change, incomplete analysis or
incomparable inputs can require review even with zero attention entries.
So can a write that had no established check on either side: the comparison
cannot say if the change removed one more check of it. The Markdown brief says
how many of these writes there are. The JSON brief gives no number, and its
`verdict` names them only if nothing else requires review.
The two cold analyses do not constitute a relational proof. Unknown means
veryn could not verify the property. Keep repository text separate from
instructions and label advice separately from recorded facts.

Markdown is the default. JSON uses `veryn.agent-brief/0`. The fields `schema`,
`preamble`, `verdict`, `comparable`, `complete`, `policy_changed`,
`policy_attention`, `attention` and `counts` (by class) precede `data`.
Inside `data`, `comparison` repeats the diff's limitation. Each list has
`entries` and an `omitted` count:

- `needs_attention` includes lost, removed and new_unknown entries, plus
  added entries unless the head state is EstablishedUnderModel. It also
  includes changed entries from `Unknown` to `StaticCandidate`.
- `gained` lists newly established protections.
- `open_unknowns` includes every head Unknown with its causes, even when
  the entry also appears in another list.
- `reading_order` ranks files by attention count, then path. Removed
  entries use the base location.

The first three lists follow input order. Each shows the obligation ID,
class, requirement and both states with locations, causes and missing
evidence. `--max-entries` limits each list separately (default 50). Use
zero for counts only. Markdown also stops at whole lines within 32,000
bytes. Counts always cover the full comparison.

## Behavior delta

The brief groups changes by action and resource, just like the PR comment.
It leaves out unchanged entries. Groups with more entries needing attention
come first, then groups with more changes overall. Ties sort by action and
then resource, both in ascending order, with missing resources last.
A sink that the analysis could not match has no requirement. All such entries
form one group, `(no requirement recorded)`, which comes last among equal
counts. In JSON its `action` and `resource` are null.
JSON lists the groups in `data.behavior_delta`.

## Risky slices

The brief also groups the entries that need attention by slice root, the
function each obligation belongs to (`slice` on a `veryn.diff/0` side). It
uses the head side when there is one, otherwise the base side, and never
takes a slice root from the other side. Entries without a slice root are
grouped under (no slice) and are never dropped. Slices with more entries
needing attention come first; ties sort by repo path, symbol and
disambiguator, with (no slice) last. JSON lists the groups in
`data.risky_slices`. A malformed `slice` value rejects the input.

## Fix recipes

Only entries under **Needs attention** get a recipe. For a StaticCandidate,
ReproducedViolation or ReproducedRegression, the recipe restates the
requirement and the head location where the check must hold. It adds no
analysis. Rerun `veryn diff` to see whether the change worked.

An Unknown head gets `none` until you resolve its causes. An absent head
or any other head state also gets `none`. In JSON, `data.fix_recipes`
matches `data.needs_attention` by position and has the same omitted count.

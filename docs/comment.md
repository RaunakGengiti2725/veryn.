# Render a pull-request comment from a diff

```text
veryn comment <diff.json> [--out <path>] [--map-url <url>]
```

`veryn comment` reads one `veryn.diff/0` JSON document written by
`veryn diff --format json` (see [docs/diff.md](diff.md#json)) and writes a
deterministic Markdown comment body to stdout or to `--out <path>`. It does
not run analysis, does not run `veryn diff`, and makes no network requests.

## Output contract

- **Sticky marker**: line 1 is `<!-- veryn-comment v1 -->`, and it appears
  exactly once in the output. Any occurrence of that exact marker in report
  text is broken with a space so the marker stays unique.
- **Headline**: states the clean condition and prints
  `no lost protections and no new unknowns between these two cold analyses`
  only when `comparable` and `complete` are true, `policy_attention` and
  `policy_changed` are false, and there are zero attention items. Otherwise
  the headline states that the change needs attention, is incomplete, or is
  not comparable, and the clean sentence never appears. It does not appear
  either if a write had no established check on either side. If nothing else
  keeps the headline from being clean, it is then
  `veryn. diff: not everything could be judged`. Otherwise the other headline
  stays. In both cases the comment says how many of these writes there are
  ([why](diff.md#classes)).
- **Policy change**: when `policy_changed` is true, the second section prints
  `policy changed: base and head were analyzed under different policies`
  before any list.
- **Counts**: class counts (`removed`, `added`, `lost`, `gained`,
  `new_unknown`, `changed`, `unchanged`) are computed from `entries` and are
  never truncated.
- **Map link**: the optional `--map-url` flag adds a `### Map` section with
  one link before Behavior delta. Only `https://` URLs of at most 2,000 bytes
  made of ASCII letters, digits, and `-._~:/?#@!$&+,;=%` are accepted;
  anything else is a usage error. The map shows the same two reports and adds
  no evidence. The CI action passes the artifact URL (a later step).
- **Section order**: Behavior delta (entries whose class is not `unchanged`,
  grouped by `(action, resource)` with null resources written as plain
  `(no resource)` outside code spans, and all entries without a requirement in
  one group with the label `(no requirement recorded)`, showing nonzero class
  counts in the fixed `Counts` order, sorted by attention count descending,
  total count descending, action, and resource with null after every string,
  with the group without a requirement last among equal counts, or `None.`
  when all entries are unchanged), Needs attention (`lost`, `removed`,
  `new_unknown`, `changed` from `Unknown` to `StaticCandidate`, and `added`
  unless head is `EstablishedUnderModel`), Gained,
  Open unknowns (every entry whose head state is `Unknown`, with its causes),
  Reading order (files with attention items, sorted by attention count
  descending, then path), and Limits (repeating the document's `comparison`
  field). Each Needs attention row ends with the same fix recipe as the agent
  brief (veryn review --for-agent): where to add the missing check, or why
  there is none.
- **Entrypoints**: the `### Entrypoints` section lists the slice root (the
  entrypoint the check belongs to) of every check listed in Needs attention
  with its count; checks with no recorded entrypoint (shared-route
  sinks, or a diff document from before slice roots) are counted on a last
  line and never dropped; it is presentation only.
- **States**: state names (`EstablishedUnderModel`, `StaticCandidate`,
  `Unknown(<causes>)`, and so on) are printed verbatim and never renamed or
  summarized.
- **Untrusted text**: all values taken from the document are rendered as
  inline code spans with a backtick fence longer than any backtick run in the
  value, padded with one space when the value starts or ends with a backtick.
  Control characters (Unicode category Cc: C0 including CR, LF and tab, DEL,
  and C1 including U+0085), U+2028, U+2029 and the bidirectional formatting
  characters U+061C, U+200E, U+200F, U+202A to U+202E and U+2066 to U+2069
  are replaced with a single space. Report text is never placed in a Markdown
  table.
- **Size cap**: output is at most 60,000 bytes, valid UTF-8, cut only at line
  boundaries. A cut list ends with
  `… and N more (see the full veryn diff JSON)`. The headline, counts, first
  section header, and limits line are never cut.

## When all seven counts are zero

This illustrative excerpt shows part of a comment for two reports that
cannot be compared.

```text
veryn. diff: not comparable

Comparison is not comparable; review the full diff JSON.

Counts

removed=0, added=0, lost=0, gained=0, new_unknown=0, changed=0, unchanged=0
```

The counts summarize the entries in the diff. Seven zeros tell you there
are no entries to count. They do not establish that the reports agree.
Read the full diff JSON to see why the comparison could not be made.

## When a list is shortened

`N more` counts rows omitted from that list alone. In **Reading order**,
each row represents a file path. This note means two paths were omitted.

```text
… and 2 more (see the full veryn diff JSON)
```

Those two files could account for five attention items, three in one file
and two in the other. The same items can appear in several lists. Use
**Counts** and the full diff JSON instead of adding the notes together.

## Exit status

| Code | Meaning |
|---|---|
| 0 | comment rendered |
| 64 | usage error; nothing is written to stdout |
| 65 | unreadable input, invalid JSON, or schema other than `veryn.diff/0`; nothing is written to stdout |
| 1 | output write error |

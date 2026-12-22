# SARIF output

`veryn analyze <dir> --format sarif` (or `--format=sarif`) prints one SARIF 2.1.0 JSON
document on one line. Add `--pretty` for indented output; both parse to the same JSON value.
Exit codes and all other options behave as they do for `--format gcc`.

The document is a projection of the same report that `--format gcc` prints. It changes no
verdict and adds no finding. Every located gcc line becomes one SARIF result, in the same
order and with the same message text (the gcc text after `veryn `).

Not validated against the official SARIF schema or any specific consumer.

## Envelope

- `$schema` is `https://json.schemastore.org/sarif-2.1.0.json` (a string only; nothing is
  fetched), `version` is `2.1.0`, and `runs` holds exactly one run.
- `tool.driver.name` is `veryn`, `semanticVersion` is the veryn version, and `rules` always
  lists the rules below in this order, so `ruleIndex` is stable.
- Object keys are written in sorted order. There are no timestamps, `invocations` or
  `originalUriBaseIds`, so the same input always gives the same bytes.

## Rules, kinds and levels

| ruleIndex | ruleId | Source | kind | level |
|---|---|---|---|---|
| 0 | veryn.EstablishedUnderModel | obligation | pass | none |
| 1 | veryn.BoundedCheckCompleted | obligation | pass | none |
| 2 | veryn.StaticCandidate | obligation | fail | warning |
| 3 | veryn.ReproducedViolation | obligation | fail | warning |
| 4 | veryn.ReproducedRegression | obligation | fail | warning |
| 5 | veryn.Unknown | obligation `Unknown(causes)`, or a syntax-only sink in an unsupported language | open | none |
| 6 | veryn.Conflict | obligation | review | none |
| 7 | veryn.Unresolved | obligation | open | none |
| 8 | veryn.UnknownObservation | located unknown observation, or a per-file diagnostic such as `ParseError` | open | none |
| 9 | veryn.UnmodeledSink | possible sink the policy does not model | review | none |
| 10 | veryn.IncompleteCoverage | coverage gap (see below) | open | none |
| 11 | veryn.UnverifiedSyntaxGuard | guard-like call matched by syntax only; not evidence that any obligation holds | informational | none |

The driver always lists all twelve rules in this order.

SARIF 2.1.0 gives every result whose kind is not `fail` the level `none`. Only the two proof
classes are ever `pass`; an Unknown, an unresolved obligation or a coverage gap never is.

Obligation results carry `partialFingerprints` with the key `veryn/taskId/v1` set to the
task id. Other results carry no fingerprint.

## Locations

Each located result has one `physicalLocation` with `artifactLocation.uri` relative to
`uriBaseId: "SRCROOT"` and `region.startLine` (1-based).

veryn columns count UTF-8 bytes. SARIF has no byte-based column kind (its default
`columnKind` is UTF-16 code units), so veryn never emits `startColumn`. The exact byte column is in the result's `properties.utf8Column`.

The URI is the repository-relative path with every byte outside the RFC 3986 unreserved
characters (`A-Z a-z 0-9 - . _ ~`) and `/` percent-encoded as uppercase `%XX`. For example
`src/a b.ts` becomes `src/a%20b.ts`, `a:b.ts` becomes `a%3Ab.ts` and `é.ts` becomes
`%C3%A9.ts`.

## Code flows and related locations

Only `veryn.StaticCandidate`, `veryn.ReproducedViolation` and `veryn.ReproducedRegression`
results carry `codeFlows` or `relatedLocations`.

- `codeFlows` copies the recorded path witness steps from entry to the sink where the required
  check is missing, in recorded order (`executionOrder` starting at 1).
- `relatedLocations` copies the recorded near misses (checks that cover another resource),
  de-duplicated in order (`id` starting at 1).

Both restate evidence already recorded in the report and add no analysis or inference. Passing,
`Unknown`, `Conflict` and `Unresolved` results never carry either key, so their absence is not
a pass. Step notes, callees, covered resources and target resources are Rust Debug-quoted, and
`[` and `]` are backslash-escaped for SARIF plain-text messages. Step and related locations
follow the same `region.startLine` and `properties.utf8Column` rule as result locations.

## Run properties

`runs[0].properties.veryn` holds what the gcc note lines say.

- Single-directory deep report: the integer counters `files`, `skipped`, `excluded_dirs`,
  `partial`, `unknown_functions`, `unknown_observations`, `unmodeled_sinks` and
  `obligations`.
- Project report (with `--coverage`, whenever a `[[sink]]` entry of the policy matches no
  call, and whenever `--format gcc` prints the project view):
  `deep` (the same eight counters for the TypeScript deep report, present only when that
  report ran; a run where only the shared route ran has no `deep` property), `project`
  (policy status, matching, enumeration completeness, lower-bound flag and the project
  counters), `files` (files that are skipped, partial or not enumeration-complete),
  `excluded_dirs`, `non_source`, `languages`, and `incomplete` (the sorted list of the
  reasons the report is incomplete, described below; empty when it is complete).
- When any file took the shared route (JavaScript, TSX and Python): `shared`, one object
  per shared-route file in path order with `path`, `grammar`, `deep` (the same eight
  counters for that file, or `null` when the file has no report) and `failure` (the shared
  route failure, such as `"Compile"`, or `null`); `obligations`, the project totals by
  class (`total`, `established`, `candidate`, `bounded`, `reproduced`, `unknown`,
  `conflict`, `unresolved`) over the deep, shared and unmatched shared obligations; and,
  when at least one shared route failed, `shared_failures`, the paths whose shared route
  failed. A shared sink the policy matched
  but no analysis reached is a result with message
  `Unknown(<causes>) shared sink grammar="<grammar>" callee="<callee>"`.

## Coverage gaps are never silent

SARIF consumers display results, not run properties. Whenever coverage has a gap, the last
result is one location-free `veryn.IncompleteCoverage` result (kind `open`, level `none`).

- Deep report: `IncompleteCoverage(skipped=<n>,partial=<n>,unknown_functions=<n>,unlocated_observations=<n>)`,
  emitted when any of these counters is nonzero. `unlocated_observations` counts unknown
  observations that have no location (and so no result of their own). Excluded directories
  are not a gap.
- Project report: `IncompleteCoverage(<reasons>)`, where `<reasons>` is the sorted,
  comma-separated list of completeness reasons that `veryn diff` uses for one side (see
  "Completeness" in [diff.md](diff.md)), for example
  `IncompleteCoverage(lower_bound,no_deep_analysis,unanalyzed_sink_sites)`. It is emitted
  exactly when `veryn diff` would call the same input incomplete, so a project report
  without policy, without deep analysis or with only a lower bound is never an empty run.
  `no_deep_analysis` means that neither the TypeScript analysis nor any file on
  the shared route (JavaScript, TSX, Python) produced a deep report.

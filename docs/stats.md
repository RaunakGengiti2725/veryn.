# Analysis statistics

Use `--stats-out` to write compact JSON counts without changing the report on
stdout. For example, from the repository root:

```sh
veryn analyze fixtures/ts/f03_alt_branch_join --format json --stats-out stats.json
```

`schema` identifies the format (`veryn-stats/1`). `policy` is `loaded` or
`no policy`. Check `enumeration_complete` before comparing projects. When
enumeration is incomplete, `lower_bound` is true: discovery may have missed
functions or sink sites. The counts do not establish a verdict.

## Discovery

`discovery` describes the project inventory, including files outside deep analysis.

| Field | What it counts |
| --- | --- |
| `files`, `files_by_status` | Source files and their breakdown into `indexed`, `partial`, `failed` and `skipped`. |
| `file_causes`, `diagnostics` | File causes and diagnostic occurrences, grouped separately by cause. A file can contribute more than once. |
| `functions`, `sink_sites`, `unanalyzed_sink_sites` | Discovered functions, sink sites and the subset of sites without analysis. |
| `languages` | Each language's `files`, `functions`, `sink_sites`, `unanalyzed_sink_sites` and `enumeration_complete` flag. |
| `unmatched_calls`, `dynamic_calls` | Calls without a match and calls with a dynamic target. |
| `excluded_dirs`, `non_source` | Excluded directories and non-source entries. |
| `syntax_sinks`, `syntax_guards` | Syntax-only sink sites by state and the total number of syntax-only guards. |

## Deep analysis

`deep` is `null` when the report has no deep analysis. Otherwise it contains:

| Field | What it counts |
| --- | --- |
| `obligations`, `obligations_by_state` | Total obligations and their breakdown by task state, including unresolved tasks. |
| `unknown_obligation_causes` | Cause occurrences on unknown obligations. One obligation can have several causes. |
| `unknowns_by_cause` | All unknown records grouped by cause, including those outside obligations. |
| `functions`, `functions_by_coverage` | Deep-analysis functions and their `Complete`, `Partial` or `Unknown` coverage. |
| `skipped_files_by_reason` | Skipped files grouped by reason. |
| `unmodeled_sinks`, `unknown_functions` | Entries in the corresponding coverage lists. |

## Function depth

`measurements.source` is `separate_pass`. After analysis, the CLI follows
the analyzed root even if it is a symlink. The pass checks each path
component below the analyzed root for symlinks and skips paths that contain
one. It reads at most `MAX_BYTES + 1` bytes (2 MiB plus one byte) per file.
It does not take a second snapshot: edits between analysis and measurement
can make the counts disagree with the report.

Consumers must accept two forms of `measurements.prescan`: the string
`"unmeasured"` or a map from language names to either a statistics object
or `"unmeasured"`. The CLI currently emits the string because it does not
yet collect pre-scan statistics.

`measurements.function_depth` has one entry per discovery language, or
`{}` for an empty inventory. Only TypeScript uses the Oxc parser here.
Other languages, including JavaScript and TSX, have the value `"unmeasured"`.

For TypeScript, `files_not_on_route` counts files outside Oxc's input set,
including `.d.ts`, `.d.mts` and `.d.cts` declarations. The remaining `files`
equal `files_measured` plus `files_not_measured`. The `not_measured` map
counts failures by cause, such as `ReadError`, `ParseError`, `FrontendPanic`
or `DepthCap`. A whole-file pre-scan rejection contributes no functions to
the histogram. The current pre-scan can reject flat files as `DepthCap`,
so a less restrictive pre-scan can increase the sample without a source change.

`functions` counts indexed bodies, including the top-level Program in each
measured file. Each body contributes its maximum syntax depth to one
`histogram` bucket. Depth resets at a nested function. `max` is the largest
depth observed, or zero for an empty sample. `over_cap` counts depths at
or above `cap` (64), exactly the `64+` bucket. A file rejected before
indexing is missing from this sample, not a file with zero deep functions.

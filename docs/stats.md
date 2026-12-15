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

### Pre-scan statistics

Consumers must accept two forms of `measurements.prescan`: the string
`"unmeasured"` when the CLI did not collect statistics, or a map with one
entry per discovery language. The CLI now emits the map, or `{}` for an
empty inventory. Only TypeScript uses this pre-scan. All other languages,
including JavaScript and TSX, have the value `"unmeasured"`.

The TypeScript object covers the same `files` as function depth, excluding
declarations. Both measurements use the same bounded read. `limits` gives
the scanner's `max_bytes`, `max_depth` and `max_tokens`.

`files` equals `files_measured` plus `files_not_measured`. The `not_measured`
map counts read failures as `ReadError` and oversized or invalid UTF-8 files
as `SkippedFile`. None of these files contribute to a histogram. A valid
empty file counts as measured.

`rejected` counts measured files by rejection cause, such as `DepthCap`.
The scanner stops at the first rejected token. The counter that triggered
the rejection includes that token, but later counters may not. These
high-water marks are lower bounds for the whole file. For example, if
the scan stops at a chain or token limit, `max_bracket_depth` may understate
the deepest nesting.

`max_bracket_depth` counts nested brackets. Between scanner boundaries,
`max_chain` counts non-closing tokens and `max_tokens` includes closing
tokens. Each field reports a `max`
and a `histogram` with one entry per measured file. The buckets are `0-15`,
`16-31`, `32-63`, `64-127`, `128-255`, `256-511`, `512-1023` and `1024+`.
An empty bucket has a count of zero.

### Function depth statistics

`measurements.function_depth` has one entry per discovery language, or
`{}` for an empty inventory. Only TypeScript uses the Oxc parser here.
Other languages, including JavaScript and TSX, have the value `"unmeasured"`.

For TypeScript, `files_not_on_route` counts files outside Oxc's input set,
including `.d.ts`, `.d.mts` and `.d.cts` declarations. The remaining `files`
equal `files_measured` plus `files_not_measured`. The `not_measured` map
counts failures by cause, such as `ReadError`, `ParseError`, `FrontendPanic`
or `DepthCap`. A whole-file pre-scan rejection contributes no functions to
the histogram. A file is rejected for its length only when it is larger
than `MAX_BYTES`, as `SkippedFile`. Otherwise the pre-scan rejects deep
nesting, or one statement, expression or class member whose token or chain
count exceeds its limits.

`functions` counts indexed bodies, including the top-level Program in each
measured file. Each body contributes its maximum syntax depth to one
`histogram` bucket. Depth resets at a nested function. `max` is the largest
depth observed, or zero for an empty sample. `over_cap` counts depths at
or above `cap` (64), exactly the `64+` bucket. A file rejected before
indexing is missing from this sample, not a file with zero deep functions.

## Shared route

When a project report has a nonempty `shared` map, the writer in
[crates/veryn-cli/src/stats.rs](../crates/veryn-cli/src/stats.rs)
(`Stats::write_canonical` and `from_report`) emits two extra top-level keys
together: `shared` and `obligations_by_state`. Both keys are omitted when
`shared` is empty.

Top-level `obligations_by_state` sums obligation states across the whole
report: `deep`, every shared file `report`, and every `unmatched` site
(counted as `Unknown`). By contrast, `deep.obligations_by_state` covers deep
analysis only, and each `shared.<path>.report.obligations_by_state` covers
that single file's report only.

`shared` is keyed by relative repository path. Each file entry has `grammar`,
`failure` (`null` or a failure kind such as `"Compile"` or `"Panic"`),
`report` (`null` or the same counts object as `deep`), `unmatched`, and
`unmatched_by_cause`. `unmatched` counts unmatched sink sites, while
`unmatched_by_cause` counts cause occurrences across those sites; one site
can record more than one cause.

The following explicitly partial JSON excerpt shows only the tested fields
from `stats_count_shared_route` in `crates/veryn-cli/src/stats.rs`. Omitted
top-level keys, per-file keys, and state buckets are not shown and are not
implied to be zero:

```json
{
  "obligations_by_state": {
    "EstablishedUnderModel": 1,
    "Unknown": 2
  },
  "shared": {
    "src/a.py": {
      "grammar": "python",
      "report": {
        "obligations": 2
      },
      "unmatched": 1,
      "unmatched_by_cause": {
        "UnsupportedConstruct": 1
      }
    },
    "z.py": {
      "failure": "Compile"
    }
  }
}
```

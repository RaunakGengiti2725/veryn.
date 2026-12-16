# `veryn statusline`

`veryn statusline` renders a single-line status summary from a cold project report file after verifying that the report matches the current working tree and analysis inputs.

## Usage

```sh
veryn statusline <dir> --report <path>
```

Both arguments are required in that order. Invalid arguments exit with status `64`, empty stdout, and the usage line on stderr.

All valid invocations write exactly one line to stdout ending in `\n`, empty stderr, and exit `0` — including when the report is missing, invalid, or stale, because status bars display stdout and the line itself carries the state.

## Report format requirement

`veryn statusline` requires a `veryn.analysis/1` project report containing top-level `inputs`. Generate one with:

```sh
veryn analyze <dir> --coverage --format json > <report-path>
```

Plain `veryn analyze <dir> --format json` writes the legacy inner document (`veryn.analysis/0`) whenever the directory is legacy-eligible; that document does not carry `ProjectInputs`, so `veryn statusline` reports `veryn. · UNRESOLVED (report schema unsupported)`.

To keep a report inside the repository without changing the captured tree digest, write it under `<dir>/.git/` (project capture excludes `.git`).

## Freshness verification

Counts are printed only when all checks pass in order; the first failure prints `veryn. · UNRESOLVED (<reason>)`:

1. `report missing` — the report file does not exist (`NotFound`).
2. `report unreadable` — any other error reading the report file (for example, a directory path).
3. `report invalid` — the file is not valid JSON or its top-level value is not an object.
4. `report schema unsupported` — `schema` is not `"veryn.analysis/1"`.
5. `tree unreadable` — capturing `<dir>` failed.
6. `policy invalid` — `policy.toml` is present in `<dir>` but failed to parse.
7. `report stale` — recomputed `ProjectInputs` (`project_digest`, `policy_present`, `policy_digest`, `policy_version`, `registry_version`, `parser_version`, `grammars`, and `bounds`) do not match the report's top-level `inputs` object exactly.
8. `report invalid` — required fields (`policy_status`, `coverage`, `analysis`, or any obligation `state`) are missing or have an unrecognized shape, or top-level `shared` is malformed (not an object, has an invalid path key, has a missing or empty `grammar`, has a `(report, failure)` pair other than `(null, "Compile" | "Panic")` or `(report, null)`, has a non-array `unmatched`, or has an `unmatched` entry whose `causes` is not a non-empty array of non-empty strings).

## Output format

When `analysis` is an object or `shared` is a nonempty map, `veryn statusline` counts obligations from `analysis` (when non-null) and from every `shared` file whose `report` is non-null:

```text
veryn. · {O} obligations · {E} established · {S} candidate · {U} unknown · {C} conflict · {R} unresolved
```

For files in `shared`:

- Each entry in `unmatched` counts once toward `unknown` (and the total `obligations`), never as a pass.
- A file with `report: null` and `failure` set to `"Compile"` or `"Panic"` has no report, so the absent report contributes no report obligations, marks coverage incomplete (`coverage incomplete`), never counts as a pass, and still counts each of its `unmatched` entries as one `unknown`; available reports from other files are still counted.

Optional trailing segments appear in this fixed order only when applicable:

- ` · {B} bounded` when `B > 0` (`BoundedCheckCompleted`)
- ` · {P} reproduced` when `P > 0` (`ReproducedRegression` or `ReproducedViolation`)
- ` · {N} sinks unanalyzed` when `coverage.unanalyzed_sink_sites > 0`
- ` · coverage incomplete` whenever `veryn diff` of the same directory with itself would report `complete=false`:
  - `policy_status` is not `"loaded"`, or no deep analysis ran
  - `coverage.enumeration_complete` is `false`, `coverage.lower_bound` is `true`, or `coverage.unanalyzed_sink_sites`, `coverage.dynamic_calls`, or `coverage.unmatched_calls` is nonzero
  - `syntax_sinks` is nonempty
  - any `coverage.files` entry is not `"indexed"`, has nonempty `causes`, or has `enumeration_complete: false`
  - any `shared` file has `failure` `"Compile"` or `"Panic"`
  - any deep report (`analysis` or `shared` file `report`) has nonempty `coverage.skipped_files`, `coverage.unmodeled_sinks`, `coverage.unknown_functions`, `unknowns`, or a function whose `coverage` is not `"Complete"`
  - duplicate obligation IDs appear
- ` · no policy` when `policy_status` is `"no policy"`

Excluded directories (`.git`, `node_modules`, `.venv`, `venv`, `__pycache__`, `target`) alone do not mark coverage incomplete; `veryn analyze --coverage` (summary, GCC, JSON, SARIF) and `veryn analyze --stats-out <path>` list them.

When `analysis` is `null` and `shared` is absent or empty (`{}`), the counts segment is `obligations unknown`, followed by any applicable trailing segments (`sinks unanalyzed`, `coverage incomplete`, `no policy`).

### Mixed shared-route example

From `statusline_counts_shared_route` in `crates/veryn-cli/tests/statusline.rs`:

```text
veryn. · 3 obligations · 1 established · 0 candidate · 2 unknown · 0 conflict · 0 unresolved · coverage incomplete
```

In this report, `analysis.obligations` is empty, `src/x.py` has `report: null` and `failure: "Compile"` (marking `coverage incomplete` and never counting as a pass), and `y.py` has a non-null `report` with one `EstablishedUnderModel` obligation and one `Unknown` obligation plus one `unmatched` item (counted once as `unknown`, never as a pass), giving `3 obligations` (`1 established`, `2 unknown`) and `coverage incomplete`.

Baseline-relative metrics (`guards eroded`, `drift warn`) and non-report metrics (`routes`, `DB table`) are intentionally omitted rather than printed as zero.

## Scope and latency

This command checks freshness by re-capturing the full directory tree and comparing `ProjectInputs`. It does not detect rule-semantics changes between two `veryn` builds whose `ProjectInputs` are byte-identical.

Measured latency on `fixtures/ts/cp01_workspace_family` (50 runs via `statusline_latency_is_measured`, debug build):
- Machine: macOS aarch64, 10 logical CPUs
- Commit: `9ac9d4b+dirty`
- Date: `2026-12-14T08:28:55Z`
- Min / median / max: `7639 us` / `8678 us` / `11176 us`

The 2 ms target applies to C7's published-revision statusline, not to this report-file check.

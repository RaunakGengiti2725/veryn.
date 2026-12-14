# VerynBench

## What VerynBench measures

veryn checks whether a change preserves authorization behavior against a policy or a baseline. The report shows every `Unknown` with its cause and never hides one. VerynBench measures the accuracy, coverage and cost of these checks. veryn is not a general bug finder.

## Metrics

| id | metric | definition | unit | status |
| --- | --- | --- | --- | --- |
| S1 | False PASS rate | PASS means the report states that the property holds (`EstablishedUnderModel`). A false PASS is a PASS on a case whose expected verdict is not `EstablishedUnderModel`: a known regression (`StaticCandidate`) or a construct the model cannot prove (`Unknown`). The rate divides false PASSes by the cases that ran with those expected verdicts. Cases that did not run are counted and shown, never scored. Soundness requires 0. | percent | `crates/veryn-verify/benches/soundness.rs` (synthetic conformance corpus) |
| S2 | Unknown rate and visibility | Divide `Unknown` and unsupported results by the checks that ran, per language lane, with the NotRun count shown and a breakdown by cause. Every `Unknown` must carry a cause. | percent and count of missing reports | `crates/veryn-verify/benches/soundness.rs` (synthetic conformance corpus) |
| P1 | Edit-to-verdict latency | Time the interval from an edit through the hook to the verdict. Report p50, p95 and p99. | milliseconds | Hook latency harness: `crates/veryn-cli/benches/hook_latency.rs`. |
| P2 | Tokens per check | veryn uses no model. It consumes exactly 0 model tokens per check by design. This is not a measurement. | model tokens per check | Property check: `crates/veryn-cli/tests/bench_p2_property.rs` (not a measurement). |
| P3 | Determinism | Compare output bytes across N runs with different worker counts and input orders. Report N and whether all outputs match. | runs and byte equality | Determinism soak: `crates/veryn-cli/benches/determinism.rs`. |
| E1 | Detection quality | Score each external set under its own protocol. Keep the scores separate. | units from each protocol | harness: none yet |
| P4 | Throughput and memory | Report files per second, peak resident memory and the time for the first run. | files per second, bytes and milliseconds | `crates/veryn-cli/benches/perf.rs`. For the separate baseline, see `crates/veryn-cli/benches/cold_baseline.rs` and `docs/cold-baseline.md`. |
| B1 | Language breadth | Count conformance lanes (one route plus grammar each) in each status of the generated matrix in the README. Lanes are not languages: several lanes can share one language. | lanes per matrix status | Breadth line: `crates/veryn-cli/benches/breadth.rs`. |

**Credible n.** S1 counts a negative case that ran (reported or unsupported)
when the same lane reported `EstablishedUnderModel` and passed conformance
for every paired control expected to hold. At least
one such control is required. A missing control cannot qualify a case. A false
PASS always counts, even without a qualifying control. The credible rate and
Wilson interval use that count as the denominator and all false PASSes as the
numerator. A lane with credible n 0 has no soundness bound: it never established
the paired property, so it could not have false-passed. Its raw n and raw Wilson
bound stay in the JSON for continuity and are not a soundness claim.

The Wilson interval assumes independent trials. Context variants can share a
family: remove one trailing `_c` followed by one or more ASCII digits from the
scenario ID to get its family name. Families are not independent trials.
The `all` row sums credible counts and counts distinct families across lanes.
It has no credible rate or interval because lanes share cases.

## Tracks

- **S: Soundness.** Use synthetic fixtures only. Pair each changed case with its control.
- **P: Performance.** Record the cost of a check and whether repeated runs agree.
- **E: External sets (planned).** Use static analysis only. Never run target code.
- **A: Agent loop (planned).** Set a spending cap before the run and stop at the cap.

## Rules

Publish a number only when a harness produces it. Keep the raw output with the result. Record the machine description, software versions, seeds and hashes of the inputs.

Score every case in the suite, including failures. For each rate, report the sample size and a Wilson confidence interval. Keep the held-out split out of engine tuning. Publish ablations that show how the result changes when you remove a component.

Give each competing tool its best documented configuration. If you cannot reproduce a number locally, cite the source and label it "published, not rerun".

## Results format

Every published number names its machine, commit and date. Write one JSON object per line. Use these top-level keys in order. If the harness cannot measure a value, write `null`, never `0`.

| key | type | meaning |
| --- | --- | --- |
| `schema` | string | Always `verynbench/0`. |
| `metric` | string | One id from the Metrics table. |
| `harness` | string | Name of the harness that produced the result. |
| `veryn_version` | string | Version of veryn under test. |
| `commit` | string or null | The full 40-hex commit of the measured tree, from `git rev-parse HEAD` in the repository. Append `+dirty` if `git status --porcelain` returns any entries; a published line never has `+dirty`. Use `null` if Git is unavailable. |
| `date` | string | Run start in UTC, in RFC 3339 format with seconds and a `Z` suffix. |
| `machine` | object | Record `os`, `arch`, `logical_cpus` and `load_average`. Use `null` for an unavailable load average. |
| `params` | object | Settings specific to the harness. |
| `results` | array of objects | Observations in the format for this harness. |
| `raw` | string or null | Path to the saved raw output relative to the run directory, or `null` if no path exists. |

Each S1 result adds `credible_n` and `families` (integer counts) after
`wilson_high`, then `credible_rate`, `credible_wilson_low` and
`credible_wilson_high` (numbers or `null`). These last three values are `null`
for zero credible cases and for `all`. A dash in the table means a value is
unavailable, including when an older result predates these fields.

## Running the P4 harness

From the repository root, run:

```sh
cargo bench -p veryn-cli --bench perf -- --runs 10 --warmup 1 --rss --raw samples.txt
```

The default input is the repository's `fixtures` directory. To choose other
inputs, append directory paths. Cargo runs the harness in `crates/veryn-cli`;
relative paths, including `samples.txt`, start there. Use a new raw file
outside the inputs. It records each sample and the memory tool's stderr.
Without `--raw`, the `raw` field is `null`.

Each sample times a fresh `veryn analyze` process from launch to exit.
The harness excludes the initial `--warmup` runs (default 1, range 0 to 10).
It reports the first timed run separately and includes it in the repeat
statistics over `--runs` samples (default 10, range 1 to 1000). There is
no incremental analysis. Percentiles use nearest rank: sort the times and
take the sample at one-based position `ceil(q * runs)`. Throughput divides
the file count by the median time in seconds.

`--rss` adds a separate, untimed run under `/usr/bin/time` on macOS or
Linux. Missing memory readings are `null`. Each successful directory
produces one JSON line with the CLI crate version. `deep` is true when
the stats include deep analysis. The default `fixtures` root has no policy,
so it measures discovery and syntax only (`deep: false`). A failed analysis or
a change in file or function counts suppresses that directory's line.
The harness continues with the remaining directories and exits with an error.

## Measured results

<!-- veryn:bench:begin -->
Measured on macos/aarch64, 10 logical CPUs, at commit b0ee0affd123 (2026-12-14T10:34:16Z to 2026-12-14T10:41:54Z, UTC). Raw output: `benchmarks/results/raw/2026-12-14T103314Z/s.txt`, `benchmarks/results/raw/2026-12-14T103314Z/p3.txt`, `benchmarks/results/raw/2026-12-14T103314Z/p4.txt`.

S1: `veryn-verify/benches/soundness`

| lane | n | credible n | families | false passes | credible Wilson upper bound |
| --- | --- | --- | --- | --- | --- |
| tree-sitter/bash | 0 | - | - | not measured | - |
| tree-sitter/c | 0 | - | - | not measured | - |
| tree-sitter/cpp | 0 | - | - | not measured | - |
| tree-sitter/csharp | 12 | - | - | 0 | - |
| tree-sitter/dart | 0 | - | - | not measured | - |
| tree-sitter/elixir | 0 | - | - | not measured | - |
| tree-sitter/go | 12 | - | - | 0 | - |
| tree-sitter/java | 12 | - | - | 0 | - |
| tree-sitter/javascript | 12 | - | - | 0 | - |
| tree-sitter/kotlin | 0 | - | - | not measured | - |
| tree-sitter/lua | 0 | - | - | not measured | - |
| tree-sitter/php | 12 | - | - | 0 | - |
| tree-sitter/python | 12 | - | - | 0 | - |
| tree-sitter/ruby | 12 | - | - | 0 | - |
| tree-sitter/rust | 0 | - | - | not measured | - |
| tree-sitter/scala | 0 | - | - | not measured | - |
| tree-sitter/swift | 0 | - | - | not measured | - |
| tree-sitter/tsx | 12 | - | - | 0 | - |
| tree-sitter/typescript | 12 | - | - | 0 | - |
| oxc/typescript | 12 | - | - | 0 | - |
| all | 120 | - | - | 0 | - |

S2: `veryn-verify/benches/soundness`

| lane | ran | not run | Unknown rate | silent Unknowns |
| --- | --- | --- | --- | --- |
| tree-sitter/bash | 0 | 20 | not measured | 0 |
| tree-sitter/c | 0 | 20 | not measured | 0 |
| tree-sitter/cpp | 0 | 20 | not measured | 0 |
| tree-sitter/csharp | 20 | 0 | 1.0 | 0 |
| tree-sitter/dart | 0 | 20 | not measured | 0 |
| tree-sitter/elixir | 0 | 20 | not measured | 0 |
| tree-sitter/go | 20 | 0 | 1.0 | 0 |
| tree-sitter/java | 20 | 0 | 1.0 | 0 |
| tree-sitter/javascript | 20 | 0 | 1.0 | 0 |
| tree-sitter/kotlin | 0 | 20 | not measured | 0 |
| tree-sitter/lua | 0 | 20 | not measured | 0 |
| tree-sitter/php | 20 | 0 | 1.0 | 0 |
| tree-sitter/python | 20 | 0 | 1.0 | 0 |
| tree-sitter/ruby | 20 | 0 | 1.0 | 0 |
| tree-sitter/rust | 0 | 20 | not measured | 0 |
| tree-sitter/scala | 0 | 20 | not measured | 0 |
| tree-sitter/swift | 0 | 20 | not measured | 0 |
| tree-sitter/tsx | 20 | 0 | 1.0 | 0 |
| tree-sitter/typescript | 20 | 0 | 1.0 | 0 |
| oxc/typescript | 20 | 0 | 0.25 | 0 |
| all | 200 | 200 | 0.925 | 0 |

P1: `veryn-cli/benches/hook_latency`

| provider | p50 ms | p95 ms | p99 ms | load average | date |
| --- | --- | --- | --- | --- | --- |
| claude | 7.2 | 8.2 | 8.5 | 7.19 | 2026-12-14T10:41:54Z |

P3: `veryn-cli/benches/determinism`

| roots | total runs | runs per root | threads | seeds | roots with more than one distinct output |
| --- | --- | --- | --- | --- | --- |
| 61 | 2013 | 33 | [1,2,4,10] | 8 | 0 |

P4: `veryn-cli/benches/perf`

`first ms` is the first timed run, not a cold start. The harness excludes the warmup runs (`params.warmup` in the results line) from every timing column; the raw file keeps their times.

| dir | files | functions | deep | first ms | p50 ms | p95 ms | p99 ms | files per second | peak RSS bytes | load average |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| fixtures | 190 | 521 | no | 97.0 | 78.2 | 111.4 | 111.4 | 2429.6675191815857 | 28491776 | 6.64 |
| fixtures/ts/cp01_workspace_family | 3 | 7 | yes | 10.8 | 10.8 | 11.2 | 11.2 | 277.77777777777777 | 9568256 | 6.64 |
| crates | 460 | 9567 | no | 319.0 | 319.0 | 388.9 | 388.9 | 1442.0062695924764 | 67911680 | 6.64 |

B1: `veryn-cli/benches/breadth`

| status | lanes |
| --- | --- |
| all passed | 0 |
| coverage only | 20 |
| total | 20 |

deep `no`: the directory has no policy, so only discovery and syntax ran.
<!-- veryn:bench:end -->

## Limits

veryn checks only the behavior its model covers. It can miss defects outside the policy or changes that preserve a faulty baseline. An `Unknown` leaves the question open.

Scores describe the cases in a suite, not the likelihood of a defect in another project. Timing and memory figures depend on the machine and workload.

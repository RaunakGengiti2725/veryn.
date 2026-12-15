# VerynBench

## What VerynBench measures

veryn checks whether a change preserves authorization behavior against a policy or a baseline. The report shows every `Unknown` with its cause and never hides one. VerynBench measures the accuracy, coverage and cost of these checks. veryn is not a general bug finder.

## Metrics

| id | metric | definition | unit | status |
| --- | --- | --- | --- | --- |
| S1 | False PASS rate | PASS means the report states that the property holds (`EstablishedUnderModel`). A false PASS is a PASS on a case whose expected verdict is not `EstablishedUnderModel`: a known regression (`StaticCandidate`) or a construct the model cannot prove (`Unknown`). The rate divides false PASSes by the cases that ran with those expected verdicts. Cases that did not run are counted and shown, never scored. Soundness requires 0. | percent | `crates/veryn-verify/benches/soundness.rs` (paired soundness corpus) |
| S2 | Unknown rate and visibility | Divide `Unknown` and unsupported results by the checks that ran, per language lane, with the NotRun count shown and a breakdown by cause. Every `Unknown` must carry a cause. | percent and count of missing reports | `crates/veryn-verify/benches/soundness.rs` (synthetic conformance corpus) |
| P1 | Edit-to-verdict latency | Time the interval from an edit through the hook to the verdict. Report p50, p95 and p99. | milliseconds | Hook latency harness: `crates/veryn-cli/benches/hook_latency.rs`. |
| P2 | Tokens per check | veryn uses no model. It consumes exactly 0 model tokens per check by design. This is not a measurement. | model tokens per check | Property check: `crates/veryn-cli/tests/bench_p2_property.rs` (not a measurement). |
| P3 | Determinism | Compare output bytes across N runs with different worker counts and input orders. Report N and whether all outputs match. | runs and byte equality | Determinism soak: `crates/veryn-cli/benches/determinism.rs`. |
| E1 | Detection quality | Score each external set under its own protocol. Keep the scores separate. | units from each protocol | harness: none yet |
| P4 | Throughput and memory | Report files per second, peak resident memory and the time for the first run. | files per second, bytes and milliseconds | `crates/veryn-cli/benches/perf.rs`. For the separate baseline, see `crates/veryn-cli/benches/cold_baseline.rs` and `docs/cold-baseline.md`. |
| B1 | Language breadth | Count conformance lanes (one route plus grammar each) in each status of the generated matrix in the README. Lanes are not languages: several lanes can share one language. | lanes per matrix status | Breadth line: `crates/veryn-cli/benches/breadth.rs`. |
| F5 | Unknown share in handlers | Count obligations with an exact policy entrypoint match and list their Unknown causes. | percent of handler obligations | `crates/veryn-cli/benches/f5.rs` |
| B2 | Judge calibration | Compare 200 verdicts with Martian's published Opus 4.5 judgments. | agreement and Cohen's kappa in permille | `crates/veryn-cli/benches/martian.rs` (not run) |

**Corpora.** S1 measures the grammars bound in `fixtures/soundness`, listed in
`fixtures/soundness/README.md`. The catalog contains 166 cases from 20 families
across contexts C0 to C8. S2 measures `fixtures/conformance`.
The harness fails if either corpus has a false PASS or differs from its
reviewed matrix. Earlier runs measured both metrics on `fixtures/conformance`.
The S1 caption identifies the corpus used for the displayed run.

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

See the [comparison pre-registration](PREREGISTRATION.md) for the research questions, datasets, scoring rules and targets.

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
| `raw` | string or null | Path to the saved raw output relative to the repository root, or `null` if no path exists. |

Each S1 result adds `credible_n` and `families` (integer counts) after
`wilson_high`, then `credible_rate`, `credible_wilson_low` and
`credible_wilson_high` (numbers or `null`). These last three values are `null`
for zero credible cases and for `all`. A dash in the table means a value is
unavailable, including when an older result predates these fields.

For new runs, use `--raw` for the S1 observations (`raw/<run>/s.txt`) and
`--raw-s2` for S2 (`raw/<run>/s2.txt`). Without `--raw-s2`, the S2 line
records `raw: null`. Earlier runs shared `s.txt` between both metrics.

## Running the S1 and S2 harness

From the repository root, create a temporary directory beside the checkout
for the raw results, then run:

```sh
out=$(mktemp -d ../veryn-bench.XXXXXX) &&
cargo bench -p veryn-verify --bench soundness -- --raw "../../$out/s.txt" --raw-s2 "../../$out/s2.txt"
```

On success the harness prints two lines, S1 for `fixtures/soundness` and S2
for `fixtures/conformance`; it exits nonzero if either corpus has a false
PASS, an unscored result, an `Unknown` without a cause or a mismatch with
its committed matrix.

The harness locates both corpora from the crate regardless of the working
directory. Cargo runs it in `crates/veryn-verify`, so the two raw output
paths must be distinct and relative to that directory. The `../../` prefix
returns to the repository root before following `$out` outside the checkout.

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

## Running the F5 harness

Run once per repository with a distinct public label. Use a capital ASCII
letter first, then up to 39 ASCII letters, digits or spaces. Keep private
identifiers out of labels. Use an absolute output path outside the project.

```sh
cargo bench -p veryn-cli --bench f5 -- --root "$ROOT" --policy "$ROOT/policy.toml" --label "Service A" --out "$OUT"
```

The harness runs `veryn analyze` once with `--coverage --format json` and
appends one JSON line. It records the first eight hex digits of the policy
SHA-256 and the language with the most files, breaking ties by name. Every
entrypoint must specify a file, symbol and disambiguator. The harness refuses
exports, missing disambiguators, unloaded policies and missing analysis.

Both analysis and shared findings count when all three slice root fields
match. Each handler obligation contributes once to the denominator. The
numerator counts Unknown obligations. The share rounds to the nearest
thousandth and displays as a percentage with one decimal place. A dash
means zero handlers or a shared route failure. Other obligations, syntax
sinks, unmatched shared sinks and skipped files appear separately.

For each cause, listing counts Unknown handler obligations that include it.
Only counts those with that cause alone. Listing counts can overlap.

## Running the B2 harness

B2 checks whether a judge agrees with the reference labels. It does not
measure how well veryn reviews code. Read the B2 sampling rule in
[the preregistration](PREREGISTRATION.md) before running the judge.

Set `DATA` to the absolute path of the pinned Martian checkout and `CACHE`
to an empty, writable directory outside the checkout. The harness reads
the Opus evaluations and the judge prompt from `offline/`. It checks their
hashes and the ordered sample before sending any prompts.

```sh
cargo bench -p veryn-cli --bench martian -- calibrate --data "$DATA" --cache "$CACHE"
```

The default judge command is
`claude -p --safe-mode --no-session-persistence --tools= --system-prompt-file system.txt --model claude-sonnet-5-5`.
The harness splits `VERYN_JUDGE_CMD` on whitespace without interpreting
quotes. Include `--model` and use a program on `PATH` or an absolute path
because the judge runs in `<cache>/judge`.

Keep the same cache for the entire run. A cache hit makes no call. If the
provider refuses a call because of a usage limit, the run stops. Run the
same command again to resume. Only calls the provider did not refuse
count toward the limit of 200.

The JSON line reports new calls, the number of refusals for this sample
(`judge_refused`), the two-by-two table, agreement and kappa. The
reference label defines each row of the table. Failed calls
and invalid replies count as disagreements and leave the score null.
Proceed only if `passed` is true: every reply must parse and kappa must
reach 600 permille.

## Measured results

<!-- veryn:bench:begin -->
Measured on macos/aarch64, 10 logical CPUs, at commit 3d41554aeb24 (2026-12-14T19:11:01Z to 2026-12-14T19:50:23Z, UTC). Raw output: `benchmarks/results/raw/2026-12-14T190048Z/s.txt`, `benchmarks/results/raw/2026-12-14T190048Z/s2.txt`, `benchmarks/results/raw/2026-12-14T190048Z/p3.txt`, `benchmarks/results/raw/2026-12-14T190048Z/p4.txt`.

S1: `veryn-verify/benches/soundness`

S1 corpus: `fixtures/soundness`

| lane | n | credible n | families | false passes | credible Wilson upper bound |
| --- | --- | --- | --- | --- | --- |
| tree-sitter/bash | 0 | 0 | 0 | not measured | - |
| tree-sitter/c | 0 | 0 | 0 | not measured | - |
| tree-sitter/cpp | 0 | 0 | 0 | not measured | - |
| tree-sitter/csharp | 0 | 0 | 0 | not measured | - |
| tree-sitter/dart | 0 | 0 | 0 | not measured | - |
| tree-sitter/elixir | 0 | 0 | 0 | not measured | - |
| tree-sitter/go | 0 | 0 | 0 | not measured | - |
| tree-sitter/java | 0 | 0 | 0 | not measured | - |
| tree-sitter/javascript | 0 | 0 | 0 | not measured | - |
| tree-sitter/kotlin | 0 | 0 | 0 | not measured | - |
| tree-sitter/lua | 0 | 0 | 0 | not measured | - |
| tree-sitter/php | 0 | 0 | 0 | not measured | - |
| tree-sitter/python | 0 | 0 | 0 | not measured | - |
| tree-sitter/ruby | 0 | 0 | 0 | not measured | - |
| tree-sitter/rust | 0 | 0 | 0 | not measured | - |
| tree-sitter/scala | 0 | 0 | 0 | not measured | - |
| tree-sitter/swift | 0 | 0 | 0 | not measured | - |
| tree-sitter/tsx | 0 | 0 | 0 | not measured | - |
| tree-sitter/typescript | 101 | 88 | 11 | 0 | 0.0418 |
| oxc/typescript | 101 | 89 | 11 | 0 | 0.0414 |
| all | 202 | 177 | 11 | 0 | - |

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
| tree-sitter/javascript | 20 | 0 | 0.25 | 0 |
| tree-sitter/kotlin | 0 | 20 | not measured | 0 |
| tree-sitter/lua | 0 | 20 | not measured | 0 |
| tree-sitter/php | 20 | 0 | 1.0 | 0 |
| tree-sitter/python | 20 | 0 | 0.35 | 0 |
| tree-sitter/ruby | 20 | 0 | 1.0 | 0 |
| tree-sitter/rust | 0 | 20 | not measured | 0 |
| tree-sitter/scala | 0 | 20 | not measured | 0 |
| tree-sitter/swift | 0 | 20 | not measured | 0 |
| tree-sitter/tsx | 20 | 0 | 0.25 | 0 |
| tree-sitter/typescript | 20 | 0 | 0.25 | 0 |
| oxc/typescript | 20 | 0 | 0.25 | 0 |
| all | 200 | 200 | 0.635 | 0 |

P1: `veryn-cli/benches/hook_latency`

| provider | p50 ms | p95 ms | p99 ms | load average | date |
| --- | --- | --- | --- | --- | --- |
| claude | 5.9 | 6.2 | 6.2 | 6.2 | 2026-12-14T19:50:23Z |

P3: `veryn-cli/benches/determinism`

| roots | total runs | runs per root | threads | seeds | roots with more than one distinct output |
| --- | --- | --- | --- | --- | --- |
| 61 | 2013 | 33 | [1,2,4,10] | 8 | 0 |

P4: `veryn-cli/benches/perf`

`first ms` is the first timed run, not a cold start. The harness excludes the warmup runs (`params.warmup` in the results line) from every timing column; the raw file keeps their times. The table rounds files per second to one decimal place and shows positive rates below 0.05 as `<0.1`.

| dir | files | functions | deep | first ms | p50 ms | p95 ms | p99 ms | files per second | peak RSS bytes | load average |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| fixtures | 256 | 784 | no | 98.2 | 96.9 | 108.5 | 108.5 | 2641.9 | 31899648 | 15.58 |
| fixtures/ts/cp01_workspace_family | 3 | 7 | yes | 11.9 | 12.4 | 22.7 | 22.7 | 241.9 | 9535488 | 15.13 |
| crates | 512 | 10974 | no | 452.2 | 442.9 | 562.9 | 562.9 | 1156.0 | 70795264 | 15.13 |

B1: `veryn-cli/benches/breadth`

| status | lanes |
| --- | --- |
| all passed | 0 |
| coverage only | 20 |
| total | 20 |

deep `no`: the directory has no policy, so only discovery and syntax ran.
<!-- veryn:bench:end -->

## Limits

The S1 and S2 false-pass counts of 0 apply to the published corpora; one false `EstablishedUnderModel` is known outside them at this commit when a write through a value read back from an object field fails to invalidate the stored object, and its fix is pending. The Python lane's S1 counts are as measured on this commit, and Python scenario expectations and Python name-resolution work were still being merged.

veryn checks only the behavior its model covers. It can miss defects outside the policy or changes that preserve a faulty baseline. An `Unknown` leaves the question open.

Scores describe the cases in a suite, not the likelihood of a defect in another project. Timing and memory figures depend on the machine and workload.

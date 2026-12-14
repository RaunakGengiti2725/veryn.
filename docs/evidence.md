# Phase A evidence index

This page is an index, not a verdict. It says where each piece of evidence lives and how to reproduce it; read the source or run the command to judge it. The generated conformance matrix in the README shows the current pass, fail, unsupported and not-run counts.

| Evidence | Status | Where | Reproduce |
| --- | --- | --- | --- |
| Adversarial fixtures: alternate-branch join, reassignment invalidation, wrong row, explicit unknowns. | in repository | `fixtures/ts/f03_alt_branch_join`, `fixtures/ts/f03_twin`, `fixtures/ts/f02_reassign_invalidates`, `fixtures/ts/fwr_wrong_row`, `fixtures/ts/fwr_via_loader`, `fixtures/ts/u_opaque_call`, `fixtures/ts/u_unbound_resource`, `fixtures/sql` | `cargo test -p veryn-cli --test fixtures_ts`, `cargo test -p veryn-cli --test fixtures_sql` |
| Cross-language conformance matrix. | in repository | `fixtures/conformance/matrix.tsv`, `fixtures/conformance/README.md`, `docs/conformance-blockers.md` | `cargo test -p veryn-verify --test conformance`, `cargo test -p veryn-cli --test readme_matrix` |
| Determinism across worker counts and input orders. | in repository | `crates/veryn-verify/tests/determinism.rs`, `crates/veryn-cli/tests/cli_determinism.rs`, `crates/veryn-cli/benches/determinism.rs` | `cargo test -p veryn-verify --test determinism`, `cargo test -p veryn-cli --test cli_determinism`, `cargo bench -p veryn-cli --bench determinism` |
| Identity stability under unrelated edits. | in repository | `crates/veryn-verify/tests/identity.rs`, `crates/veryn-verify/tests/identity_churn.rs`, `docs/identity-churn.md` | `cargo test -p veryn-verify --test identity`, `cargo test -p veryn-verify --test identity_churn` |
| Unknown rate and depth measurements on synthetic fixtures. | in repository | `docs/stats.md`, `crates/veryn-cli/tests/stats_out.rs`, `crates/veryn-verify/tests/shared_depth_e2e.rs`, `crates/veryn-verify/benches/soundness.rs` | `cargo test -p veryn-cli --test stats_out`, `cargo test -p veryn-verify --test shared_depth_e2e`, `cargo bench -p veryn-verify --bench soundness` |
| Unknown rate on real handler code. | in repository | `docs/unknown-rate-real.md` | `cargo test -p veryn-cli --test unknown_rate_doc` |
| Cold throughput baseline. | in repository | `docs/cold-baseline.md`, `crates/veryn-cli/benches/cold_baseline.rs`, `crates/veryn-cli/benches/perf.rs` | `cargo test -p veryn-cli --test cold_baseline`, `cargo bench -p veryn-cli --bench cold_baseline`, `cargo bench -p veryn-cli --bench perf` |
| Documented IR version, summary version and report schema. | in repository | `docs/versions.md`, `docs/report-format.md` | `cargo test -p veryn-cli --test docs_versions`, `cargo test -p veryn-cli --test report_doc` |
| Module resolution over an immutable snapshot. | in repository | `crates/veryn-lang/tests/oxc_resolver_snapshot_fs.rs` | `cargo test -p veryn-lang --test oxc_resolver_snapshot_fs` |
| Function summaries agree with inlining. | in repository | `crates/veryn-verify/tests/interproc.rs` | `cargo test -p veryn-verify --test interproc` |
| Per-version summary goldens for recursive functions. | in repository | `crates/veryn-verify/tests/interproc/scc.rs`, `crates/veryn-verify/tests/interproc/fixture4/golden` | `cargo test -p veryn-verify --test interproc` |
| VerynBench methodology and harnesses. | in repository | `benchmarks/README.md`, `crates/veryn-verify/benches/soundness.rs`, `crates/veryn-cli/benches/hook_latency.rs`, `crates/veryn-cli/benches/determinism.rs`, `crates/veryn-cli/benches/perf.rs`, `crates/veryn-cli/benches/cold_baseline.rs`, `crates/veryn-cli/benches/breadth.rs` | `cargo bench -p veryn-verify --bench soundness`, `cargo bench -p veryn-cli --bench hook_latency`, `cargo bench -p veryn-cli --bench determinism`, `cargo bench -p veryn-cli --bench perf`, `cargo bench -p veryn-cli --bench cold_baseline`, `cargo bench -p veryn-cli --bench breadth` |
| First published VerynBench results. | in repository | `benchmarks/results/2026-12-14.jsonl` | `cargo test -p veryn-cli --test bench_table` |

The project risk register is maintained outside this repository.

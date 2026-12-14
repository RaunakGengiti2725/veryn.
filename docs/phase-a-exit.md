# Phase A exit report

This report records what the Phase A exit evidence shows. Every result names the command or file it comes from. A result marked PENDING has not been recorded yet.

The [evidence index](evidence.md) lists where to find each item and how to reproduce it.

## Exit fixtures

What would show it fails: A TypeScript, JavaScript or Python fixture with a SQL sink gives the wrong verdict for an alternate-branch join, reassignment invalidation, a wrong row or an explicit unknown.

Evidence: `fixtures/conformance/matrix.tsv`, `fixtures/ts`, `fixtures/sql`

Result: Measured on commit ce661fbe8d5c9bf197e228d669134c3a21b42c0b, macos/aarch64, Rust 1.100.1, 2026-12-14 UTC. `cargo test -p veryn-cli --test fixtures_ts -- --nocapture` ran 11 tests with 0 failures and `cargo test -p veryn-cli --test fixtures_sql -- --nocapture` ran 17 tests with 0 failures, so each `expected.json` below is the analyzer output at that commit. Alternate-branch join (all TypeScript fixture sinks are SQL): `fixtures/ts/f03_alt_branch_join` (`EstablishedUnderModel`), `fixtures/ts/f03_twin` (`StaticCandidate`), `fixtures/ts/f03_alt_branch_join_edit` (`EstablishedUnderModel`); in `fixtures/conformance/matrix.tsv` (`both_arms`, `one_arm`, `distinct_join`), TypeScript has 6 rows agreeing (`oxc/typescript` and `tree-sitter/typescript`) and 3 differing (`tree-sitter/tsx`), JavaScript has 0 agreeing and 3 differing (`tree-sitter/javascript`), Python has 0 agreeing and 3 differing (`tree-sitter/python`), 0 not run, 0 unsupported (per-row detail is in the conformance matrix). Reassignment invalidation (all TypeScript fixture sinks are SQL): `fixtures/ts/f02_reassign_invalidates` (`StaticCandidate`), `fixtures/ts/f02_variant_non_guard` (`StaticCandidate`), `fixtures/ts/f02_variant_loader_receives_principal` (`Unknown(OpaqueCall)`), `fixtures/ts/f06_rebind_cold_v1` (`EstablishedUnderModel`), `fixtures/ts/f06_rebind_cold_v2` (`StaticCandidate`); in `fixtures/conformance/matrix.tsv` (`alias`, `rebound`, `stable_loop`, `loop_rebound`), TypeScript has 8 rows agreeing (`oxc/typescript` and `tree-sitter/typescript`) and 4 differing (`tree-sitter/tsx`), JavaScript has 0 agreeing and 4 differing (`tree-sitter/javascript`), Python has 0 agreeing and 4 differing (`tree-sitter/python`), 0 not run, 0 unsupported (per-row detail is in the conformance matrix). Wrong row (all TypeScript fixture sinks are SQL): `fixtures/ts/fwr_wrong_row` (`StaticCandidate`), `fixtures/ts/fwr_via_loader` (`StaticCandidate`); in `fixtures/conformance/matrix.tsv` (`sql_key`, `sql_wrong_key`, `loader_equal`, `loader_other`), TypeScript has 4 rows agreeing (`oxc/typescript` and `tree-sitter/typescript` on `sql_key` and `sql_wrong_key`) and 8 differing (`oxc/typescript` and `tree-sitter/typescript` on `loader_equal` and `loader_other`, plus `tree-sitter/tsx` on all four), JavaScript has 0 agreeing and 4 differing (`tree-sitter/javascript`), Python has 0 agreeing and 4 differing (`tree-sitter/python`), 0 not run, 0 unsupported (per-row detail is in the conformance matrix). Explicit unknown (all TypeScript fixture sinks are SQL): `fixtures/ts/u_unresolved_sql_concat`, `fixtures/ts/u_unresolved_sql_template` and `fixtures/ts/u_unresolved_sql_variable` (each `Unknown(UnresolvedSql)`), and `fixtures/ts/u_unsupported_sql_empty`, `fixtures/ts/u_unsupported_sql_extra`, `fixtures/ts/u_unsupported_sql_join`, `fixtures/ts/u_unsupported_sql_multiple`, `fixtures/ts/u_unsupported_sql_or`, `fixtures/ts/u_unsupported_sql_short` and `fixtures/ts/u_unsupported_sql_subquery` (each `Unknown(UnsupportedSql)`); in `fixtures/conformance/matrix.tsv` (`sql_nonliteral`, `dynamic_call`, `shadowed_check`), TypeScript has 4 rows agreeing (`oxc/typescript` on all three, `tree-sitter/typescript` on `sql_nonliteral`) and 5 differing (`tree-sitter/typescript` on `dynamic_call` and `shadowed_check`, plus `tree-sitter/tsx` on all three), JavaScript has 0 agreeing and 3 differing (`tree-sitter/javascript`), Python has 0 agreeing and 3 differing (`tree-sitter/python`), 0 not run, 0 unsupported (per-row detail is in the conformance matrix). JavaScript and Python have no fixture directories; their evidence is the conformance rows above. In `fixtures/sql`, 15 TypeScript SQL fixture directories (47 obligations total: 10 `EstablishedUnderModel`, 9 `StaticCandidate`, 28 `Unknown`) include 2 wrong-row directories, `fixtures/sql/sql_delete_wrong` (1 `StaticCandidate`) and `fixtures/sql/sql_insert_wrong_parent` (2 `StaticCandidate`), and 13 other SQL fixture directories (10 `EstablishedUnderModel`, 6 `StaticCandidate`, 28 `Unknown`). Not covered: JavaScript and Python are measured only through conformance lanes, and the conformance join and reassignment scenarios use a non-SQL sink (`publish`); only the `sql_` and `loader_` scenarios have a SQL sink.

## Join and closure semantics

What would show it fails: A join or closure fixture reaches `EstablishedUnderModel` but its equivalent twin does not.

Evidence: `fixtures/ts/f03_alt_branch_join`, `fixtures/ts/f03_twin`, `fixtures/conformance/matrix.tsv`

Result: Measured on commit 7cf61070c94d09cb83402ffc8a5383ae4730da23, macos/aarch64, Rust 1.100.1, 2026-12-14 UTC. `cargo test -p veryn-cli --test fixtures_ts -- --nocapture` ran 11 tests with 0 failures, so each `expected.json` below is the analyzer output at that commit. `fixtures/ts/f03_alt_branch_join` (`updateWorkspace`, `src/workspace.ts:9:9`, `EstablishedUnderModel`) versus `fixtures/ts/f03_twin` (`updateWorkspace`, `src/workspace.ts:9:9`, `StaticCandidate`); `fixtures/ts/label_exit` (`updateWorkspace`, `src/workspace.ts:12:9`, `EstablishedUnderModel`) versus `fixtures/ts/label_exit_twin` (`updateWorkspace`, `src/workspace.ts:11:9`, `StaticCandidate`); `fixtures/ts/loop_guard` (`updateWorkspace`, `src/workspace.ts:8:11`, `EstablishedUnderModel`) versus `fixtures/ts/loop_guard_twin` (`updateWorkspace`, `src/workspace.ts:8:11`, `StaticCandidate`); `fixtures/ts/switch_fallthrough` (`updateWorkspace`, `src/workspace.ts:10:13`, `EstablishedUnderModel`) versus `fixtures/ts/switch_fallthrough_twin` (`updateWorkspace`, `src/workspace.ts:9:13`, `StaticCandidate`). In `fixtures/conformance/matrix.tsv`, for each of `both_arms`, `one_arm` and `distinct_join` across all 20 lanes, 1 lane agrees with its expected verdict (`oxc/typescript`), 9 lanes differ, 10 lanes are not run and 0 lanes are unsupported: `tree-sitter/csharp`, `tree-sitter/go`, `tree-sitter/java`, `tree-sitter/javascript`, `tree-sitter/php` and `tree-sitter/ruby` report `Unknown` on `both_arms` and `one_arm` and differ on `distinct_join` (causes `InterproceduralNotSupported` and `UnsupportedConstruct`); `tree-sitter/python`, `tree-sitter/tsx` and `tree-sitter/typescript` report `Unknown` on `both_arms` and `one_arm` and differ on `distinct_join` because paired controls `both_arms` and `one_arm` did not agree; `tree-sitter/bash`, `tree-sitter/c`, `tree-sitter/cpp`, `tree-sitter/dart`, `tree-sitter/elixir`, `tree-sitter/kotlin`, `tree-sitter/lua`, `tree-sitter/rust`, `tree-sitter/scala` and `tree-sitter/swift` are not run (adapter not connected to the conformance harness). No closure twin fixture exists in `fixtures/ts` at this commit, so closure semantics are not measured by this row.

## No unsound proof from modeled constructs

What would show it fails: The analyzer reports `EstablishedUnderModel` for an obligation that depends on a construct it marks as unsupported.

Evidence: `fixtures/ts/u_opaque_call`, `crates/veryn-verify/benches/soundness.rs`

Result: Measured on commit 2495796fa41d609445c0073bb724dfcefe5dd222, macos/aarch64, Rust 1.100.1, 2026-12-14 UTC. `cargo test -p veryn-cli --test fixtures_ts -- --nocapture` ran 11 tests with 0 failures, so each `expected.json` below is the analyzer output at that commit. The 22 fixture directories in `fixtures/ts` whose names start with u_ report 19 obligations: 0 EstablishedUnderModel, 0 StaticCandidate and 19 Unknown. Unknown causes: UnsupportedSql 7, UnresolvedSql 3, InterproceduralNotSupported 2, OpaqueCall 2, ContextUnsupported 1, DynamicCall 1, UnboundResource 1, UnmodeledDecorator 1, UnsupportedConstruct 1. `fixtures/ts/u_parse_error_fatal`, `fixtures/ts/u_parse_error_recovered` and `fixtures/ts/u_parse_error_semantic` each report zero obligations and one file-level ParseError. `cargo test -p veryn-verify --test conformance never_prove -- --nocapture` ran 4 tests with 0 failures, which check that no lane reports EstablishedUnderModel for a scenario whose expected verdict is not a proof, over 10 lanes. The soundness benchmark results file `benchmarks/results/2026-12-14T103314Z.jsonl` (commit b0ee0af) records 120 negative rows, of which 0 report EstablishedUnderModel.

## Determinism

What would show it fails: Changing only the worker count or input order changes the output.

Evidence: `crates/veryn-verify/tests/determinism.rs`, `crates/veryn-cli/tests/cli_determinism.rs`

Result: Measured on commit 9bb7edd1a9893387a4f1786c12f4b44531ab8355, macos/aarch64, Rust 1.100.1, 2026-12-14 UTC. `cargo test -p veryn-verify --test determinism -- --nocapture` analyzed 42 snapshots (41 TypeScript fixture directories and one mixed snapshot that includes a frontend panic) at worker counts 1, 2, 4 and 10 with 8 input-order seeds each and found 0 byte differences from the sequential reference report. `cargo test -p veryn-cli --test cli_determinism -- --include-ignored --nocapture` ran 41 TypeScript fixture roots and one generated root that mixes failing and healthy inputs at thread counts 1 and 8 with input-order seeds 1, 2 and 3, and 61 fixture roots (41 TypeScript, 19 conformance and 1 universal) at thread counts 1, 2, 4 and 10 with input-order seeds 1 to 8 (32 JSON runs per root, plus summary, gcc, stats and coverage runs at thread counts 1 and 10 with seeds 1 and 8), and found 0 differences in the JSON report or stats bytes.

## Identity stability

What would show it fails: An unrelated edit changes a semantic key or the ID of an untouched obligation.

Evidence: `crates/veryn-verify/tests/identity.rs`, `crates/veryn-verify/tests/identity_churn.rs`

Result: Measured on commit 9bb7edd1a9893387a4f1786c12f4b44531ab8355, macos/aarch64, Rust 1.100.1, 2026-12-14 UTC. `cargo test -p veryn-verify --test identity` ran 5 identity tests with 0 failures. `cargo test -p veryn-verify --test identity_churn -- --include-ignored --nocapture` measured 4 lanes over 20 cases and 250 obligations per lane: comments and blank lines, an added or reordered unrelated function, and an unused local changed 0 semantic keys or obligation IDs and 0 verdicts; renaming the entry changed 20 of 250 identities per lane, all rooted in the renamed entry, and 0 verdicts. 6 active lanes had no edit-syntax entry and are recorded as NotMeasured.

## Unknown rate on real handlers

What would show it fails: The share of sink obligations marked `Unknown` in real handler code exceeds the agreed threshold.

Evidence: `docs/stats.md` describes the counts; the [evidence index](evidence.md) tracks the separate measurement on real handlers.

Result: PENDING(unknown-rate-on-real-handlers): Record the total sink obligations, the Unknown share by cause and the comparison with the threshold.

## Language-neutral IR

What would show it fails: Representing Python behavior requires Python-specific semantics in the shared intermediate representation (IR).

Evidence: `docs/ir-python-sketch.md`, `fixtures/conformance/matrix.tsv`

Result: Measured on commit 557768792e728bcf7d36a4de1032e58b1306d608, macos/aarch64, Rust 1.100.1, 2026-12-14 UTC. `crates/veryn-core/src/ir/mod.rs` defines `Instr` (8), `Terminator` (9), `Operand` (3), `Callee` (4), `LocalName` (2), `ConstValue` (5), `OpaqueReason` (2), `AllocKind` (3), `UnsupportedReason` (12), `Point` (2), `FunctionCoverage` (2), `ImportedName` (3) and `IrError` (22), plus re-exported `PendingKind` (5) in `crates/veryn-core/src/ir/finally.rs`. 6 non-merge commits (plus 1 merge commit) changed the IR after `docs/ir-python-sketch.md` was added at `398d6a0`; they added `Terminator::Completion` and 2 `IrError` variants (`3070d48`), `Terminator::Region` (`e894162`), `Instr::IsNullish` (`d7245fc`), the `Instr::fallible` method (`4d42da9`), `Terminator::EnterFinally`, `Terminator::ExitFinally`, `FunctionIr::finalizers`, `Finalizer`, `FinalizerId`, `PendingKind` and 9 `IrError` variants (`160f9b7`), and resume-chain validation (`db21a14`). Of the 5 added instruction and terminator variants, 1 (`Terminator::Region`) is emitted by both the Oxc TypeScript route and the shared route, 3 (`Instr::IsNullish`, `Terminator::EnterFinally`, `Terminator::ExitFinally`) only by the shared route outside language-gated code, 1 (`Terminator::Completion`) by neither frontend yet, and 0 only by Python-gated code (none). The IR source (excluding tests) mentions Python 1 time, in a doc comment (`crates/veryn-core/src/ir/mod.rs` line 5). In `fixtures/conformance/matrix.tsv`, lane `tree-sitter/python` has 0 scenarios that agree, 20 that differ (`alias`, `both_arms`, `failure_exits`, `failure_swallowed`, `imported_check`, `loader_equal`, `loader_other`, `one_arm`, `rebound`, `sql_key`, `sql_wrong_key`, `stable_loop`, `straight`, `wrong_principal`, `wrong_resource` report `Unknown` instead of their expected verdict; `dynamic_call`, `shadowed_check`, `sql_nonliteral` report Unknown with cause `UnsupportedConstruct` instead of their expected exact causes; `distinct_join` and `loop_rebound` differ because their paired controls did not agree), 0 not run and 0 unsupported. Open items 1 to 7 of the sketch: (1) `try` and `finally` exception edges handled by `3070d48`, `e894162` and `160f9b7` plus `Terminator::Unknown` cause recording in `crates/veryn-verify/src/bind.rs`, while `with` remains open; (2) item keys vs attributes open (`Field` un-namespaced); (3) implicit hooks open (`PropertyReadsPure` only in `crates/veryn-core/src/evidence.rs`); (4) keyword binding open (`NamedArgument` and `SpreadArgument`); (5) closure rebinding rejected rather than modeled (`crates/veryn-lang/src/ts/lower/mod.rs` and `crates/veryn-lang/src/shared/lower/closures.rs`); (6) non-literal strings open (no `NonLiteralString` flag); (7) free-variable reads open (`Operand` has `Local`, `Const`, `This` only; value-position reads stay `Unsupported`).

## Summaries agree with inlining

What would show it fails: Replacing an inlined function body with its summary changes an obligation's verdict.

Evidence: `crates/veryn-verify/tests/interproc.rs`

Result: Measured on commit 2495796fa41d609445c0073bb724dfcefe5dd222, macos/aarch64, Rust 1.100.1, 2026-12-14 UTC. `cargo test -p veryn-verify --test interproc` ran 107 tests with 0 failures. Those tests compare each summarized call with a hand-inlined twin. A census of the compared obligations, taken with a print added to the comparison helper on top of that commit (the print is not in the repository), counts 62 obligation pairs: 34 TypeScript and 28 Python. 42 pairs have the same entry, sink, verdict and causes on both sides. 20 pairs differ: `summary_always_throwing_helper_establishes_nothing` (TypeScript): summary Unknown with cause InterproceduralNotSupported, inlined twin StaticCandidate with no causes; `summary_always_throwing_helper_establishes_nothing` (Python): summary Unknown with cause InterproceduralNotSupported, inlined twin StaticCandidate with no causes; `summary_guard_on_one_of_two_returns` (TypeScript): summary Unknown with cause InterproceduralNotSupported, inlined twin StaticCandidate with no causes; `summary_guard_on_one_of_two_returns` (Python): summary Unknown with cause InterproceduralNotSupported, inlined twin StaticCandidate with no causes; `summary_helper_catches_guard_failure` (TypeScript): summary Unknown with cause InterproceduralNotSupported, inlined twin StaticCandidate with no causes; `summary_helper_catches_guard_failure` (Python): summary Unknown with cause OpaqueCall, inlined twin StaticCandidate with no causes; `summary_helper_escape_then_opaque` (TypeScript): summary Unknown with cause OpaqueCall, inlined twin Unknown with cause UnsupportedConstruct; `summary_helper_returns_param_alias` (TypeScript): summary Unknown with causes InterproceduralNotSupported and OpaqueCall, inlined twin StaticCandidate with no causes; `summary_helper_rewrites_guarded_field` (TypeScript): summary Unknown with causes InterproceduralNotSupported and OpaqueCall, inlined twin StaticCandidate with no causes; `summary_helper_rewrites_guarded_field` (TypeScript): summary Unknown with cause InterproceduralNotSupported, inlined twin StaticCandidate with no causes; `summary_partial_helper_guard` (TypeScript): summary Unknown with cause InterproceduralNotSupported, inlined twin StaticCandidate with no causes; `summary_partial_helper_guard` (Python): summary Unknown with cause InterproceduralNotSupported, inlined twin StaticCandidate with no causes; `summary_recursive_helper_guard_only_in_callee_is_unknown` (TypeScript): summary Unknown with cause InterproceduralNotSupported, inlined twin EstablishedUnderModel with no causes; `summary_recursive_helper_guard_only_in_callee_is_unknown` (TypeScript): summary Unknown with cause InterproceduralNotSupported, inlined twin EstablishedUnderModel with no causes; `summary_recursive_helper_guard_only_in_callee_is_unknown` (Python): summary Unknown with cause InterproceduralNotSupported, inlined twin EstablishedUnderModel with no causes; `summary_returned_guard_promise_gap` (TypeScript): summary StaticCandidate with no causes, inlined twin EstablishedUnderModel with no causes; `summary_swallowed_async_helper_guard` (Python): summary Unknown with cause InterproceduralNotSupported, inlined twin StaticCandidate with no causes; `summary_swallowed_helper_guard` (TypeScript): summary Unknown with cause InterproceduralNotSupported, inlined twin StaticCandidate with no causes; `summary_swallowed_helper_guard` (Python): summary Unknown with cause InterproceduralNotSupported, inlined twin StaticCandidate with no causes; `summary_unknown_helper_makes_caller_unknown` (TypeScript): summary Unknown with cause OpaqueCall, inlined twin Unknown with cause UnsupportedConstruct. In 0 pairs the summary side reports EstablishedUnderModel while the inlined twin does not. The recursion tests in `crates/veryn-verify/tests/interproc/scc.rs` and the opaque and ineligible helper checks are not part of this census.

## Evidence before Phase B

- Fixture matrix: `fixtures/conformance/matrix.tsv`
- Determinism report: `docs/determinism.md`
- Identity stability report: `docs/identity-churn.md`
- Unknown rate on real handlers: PENDING(evidence-before-phase-b)
- Depth measurements on synthetic fixtures: `crates/veryn-verify/tests/shared_depth_e2e.rs`
- Cold throughput baseline: `docs/cold-baseline.md`
- IR version: `docs/versions.md`
- Summary version: `docs/versions.md`
- Report schema: `docs/report-format.md`
- Per-version summary goldens for recursive functions: `crates/veryn-verify/tests/interproc/fixture4/golden`
- Project risk register (kept outside this repository): PENDING(evidence-before-phase-b)

## Launch bar

Can a new user complete this workflow in under five minutes?

### Install

What would show it fails: A new user cannot install `veryn` with one documented command.

Evidence: `docs/install.md`, `crates/veryn-cli/tests/install_path.rs`

Result: PENDING(install): Record the command, platform, elapsed time and outcome.

### First result on your own repository

What would show it fails: The analyzer treats an unconfirmed proposal as proof or leaves out the location, verdict or reason after policy review.

Evidence: `docs/init.md`, `docs/diagnostics.md`

Result: PENDING(first-result-on-your-own-repository): Record the policy review steps and the first diagnostic on a user's repository.

### Compare two runs

What would show it fails: A comparison of two cold runs misses a lost or gained protection or a new unknown, or treats missing evidence as proof.

Evidence: `docs/diff.md`, `crates/veryn-cli/tests/diff.rs`

Result: Measured on commit eddae17ab995bcc541b1171910492f477535d8aa, macos/aarch64, Rust 1.100.1, 2026-12-14 UTC. `cargo test -p veryn-cli --test diff` ran 11 tests with 0 failures. `veryn diff` on five fixture pairs, each run twice with identical output: `fixtures/ts/f03_alt_branch_join` to `fixtures/ts/f03_twin` exited 3 and reported 1 lost and 0 in every other category, with lost at `src/workspace.ts:9:9`, EstablishedUnderModel to StaticCandidate (no derivation for ws#0.id@0); incomplete base causes enumeration_incomplete, file_causes, file_enumeration_incomplete, files_not_indexed, lower_bound, incomplete head causes enumeration_incomplete, file_causes, file_enumeration_incomplete, files_not_indexed, lower_bound, policy changed false; `fixtures/ts/f03_twin` to `fixtures/ts/f03_alt_branch_join` exited 3 and reported 1 gained and 0 in every other category, with no per-obligation line, because the text summary lists only attention items. Two identical `veryn diff` runs with `--format json` showed gained at `src/workspace.ts:9:9`, StaticCandidate to EstablishedUnderModel; incomplete base causes enumeration_incomplete, file_causes, file_enumeration_incomplete, files_not_indexed, lower_bound, incomplete head causes enumeration_incomplete, file_causes, file_enumeration_incomplete, files_not_indexed, lower_bound, policy changed false; `fixtures/ts/f03_alt_branch_join` to `fixtures/ts/f03_alt_branch_join_edit` exited 3 and reported 1 unchanged and 0 in every other category, with no per-obligation line, because the text summary lists only attention items. Two identical `veryn diff` runs with `--format json` showed unchanged at `src/workspace.ts:10:9`, EstablishedUnderModel to EstablishedUnderModel; incomplete base causes enumeration_incomplete, file_causes, file_enumeration_incomplete, files_not_indexed, lower_bound, incomplete head causes enumeration_incomplete, file_causes, file_enumeration_incomplete, files_not_indexed, lower_bound, policy changed false; `fixtures/ts/f06_rebind_cold_v2` to `fixtures/ts/u_dynamic_call` exited 3 and reported 1 new_unknown and 0 in every other category, with new_unknown at `src/workspace.ts:5:9`, StaticCandidate to Unknown (DynamicCall); incomplete base causes enumeration_incomplete, file_causes, file_enumeration_incomplete, files_not_indexed, lower_bound, incomplete head causes analysis_unknowns, dynamic_calls, enumeration_incomplete, file_causes, file_enumeration_incomplete, files_not_indexed, functions_not_complete, lower_bound, unanalyzed_sink_sites, policy changed true; `fixtures/ts/f03_alt_branch_join` to `fixtures/ts/u_parse_error_fatal` exited 3 and reported 1 removed and 0 in every other category, with removed at `src/workspace.ts:9:9`, EstablishedUnderModel to absent; incomplete base causes enumeration_incomplete, file_causes, file_enumeration_incomplete, files_not_indexed, lower_bound, incomplete head causes analysis_unknowns, enumeration_incomplete, file_causes, file_enumeration_incomplete, files_not_indexed, lower_bound, parse_error, policy changed true.

### In the agent loop

What would show it fails: After setup, an edit triggers no check or the agent or user cannot see what changed.

Evidence: `docs/hooks.md`, `crates/veryn-cli/tests/hook_providers.rs` cover simulated events, not live integrations.

Result: PENDING(in-the-agent-loop): Record setup and post-edit feedback for each agent separately from simulations.

### Demo on the front page

What would show it fails: A reader cannot reproduce the lost permission check in the README demo in thirty seconds.

Evidence: `README.md`, `crates/veryn-cli/tests/readme_demo.rs`

Result: Measured on commit d7e0fcae4f6147a54e8d50b28047663c319852cd, macos/aarch64, Rust 1.100.1, 2026-12-14 UTC. `cargo test -p veryn-cli --test readme_demo` ran 6 tests with 0 failures; it compares the demo output in `README.md` byte for byte with a real run. With `veryn` built by the documented debug build command, `veryn diff fixtures/ts/f03_alt_branch_join fixtures/ts/f03_twin` took a median of 0.03 seconds wall time over 5 runs (minimum 0.02, maximum 3.28), exited with status 3 each time and printed the same output each time. It reports `removed=0 added=0 lost=1 gained=0 new_unknown=0 changed=0 unchanged=0` and the change `lost src/workspace.ts:9:9 query EstablishedUnderModel -> StaticCandidate missing: no derivation for ws#0.id@0`. The build time is not included.

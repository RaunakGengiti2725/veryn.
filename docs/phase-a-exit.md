# Phase A exit report

This report records what the Phase A exit evidence shows. Every result names the command or file it comes from. A result marked PENDING has not been recorded yet.

The [evidence index](evidence.md) lists where to find each item and how to reproduce it.

## Exit fixtures

What would show it fails: A TypeScript, JavaScript or Python fixture with a SQL sink gives the wrong verdict for an alternate-branch join, reassignment invalidation, a wrong row or an explicit unknown.

Evidence: `fixtures/conformance/matrix.tsv`, `fixtures/ts`, `fixtures/sql`

Result: PENDING(exit-fixtures): Record expected and actual verdicts by case and language, including any missing cases.

## Join and closure semantics

What would show it fails: A join or closure fixture reaches `EstablishedUnderModel` but its equivalent twin does not.

Evidence: `fixtures/ts/f03_alt_branch_join`, `fixtures/ts/f03_twin`, `fixtures/conformance/matrix.tsv`

Result: PENDING(join-and-closure-semantics): List each pair and the verdict for each twin.

## No unsound proof from modeled constructs

What would show it fails: The analyzer reports `EstablishedUnderModel` for an obligation that depends on a construct it marks as unsupported.

Evidence: `fixtures/ts/u_opaque_call`, `crates/veryn-verify/benches/soundness.rs`

Result: PENDING(no-unsound-proof-from-modeled-constructs): Record the unsupported cases and their verdicts.

## Determinism

What would show it fails: Changing only the worker count or input order changes the output.

Evidence: `crates/veryn-verify/tests/determinism.rs`, `crates/veryn-cli/tests/cli_determinism.rs`

Result: PENDING(determinism): Record the worker counts, input orders and any differences between runs.

## Identity stability

What would show it fails: An unrelated edit changes a semantic key or the ID of an untouched obligation.

Evidence: `crates/veryn-verify/tests/identity.rs`, `crates/veryn-verify/tests/identity_churn.rs`

Result: PENDING(identity-stability): Record how many untouched keys and IDs changed for each edit.

## Unknown rate on real handlers

What would show it fails: The share of sink obligations marked `Unknown` in real handler code exceeds the agreed threshold.

Evidence: `docs/stats.md` describes the counts; the [evidence index](evidence.md) tracks the separate measurement on real handlers.

Result: PENDING(unknown-rate-on-real-handlers): Record the total sink obligations, the Unknown share by cause and the comparison with the threshold.

## Language-neutral IR

What would show it fails: Representing Python behavior requires Python-specific semantics in the shared intermediate representation (IR).

Evidence: `docs/ir-python-sketch.md`, `fixtures/conformance/matrix.tsv`

Result: PENDING(language-neutral-ir): List the Python cases and any changes they require in the shared IR.

## Summaries agree with inlining

What would show it fails: Replacing an inlined function body with its summary changes an obligation's verdict.

Evidence: `crates/veryn-verify/tests/interproc.rs`

Result: PENDING(summaries-agree-with-inlining): Record the paired verdicts and identify any differences.

## Evidence before Phase B

- Fixture matrix: `fixtures/conformance/matrix.tsv`
- Determinism report: PENDING(evidence-before-phase-b)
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

Result: PENDING(compare-two-runs): Record the changes, their locations and any gaps in either run.

### In the agent loop

What would show it fails: After setup, an edit triggers no check or the agent or user cannot see what changed.

Evidence: `docs/hooks.md`, `crates/veryn-cli/tests/hook_providers.rs` cover simulated events, not live integrations.

Result: PENDING(in-the-agent-loop): Record setup and post-edit feedback for each agent separately from simulations.

### Demo on the front page

What would show it fails: A reader cannot reproduce the lost permission check in the README demo in thirty seconds.

Evidence: `README.md`, `crates/veryn-cli/tests/readme_demo.rs`

Result: PENDING(demo-on-the-front-page): Record the demo command, elapsed time and reported change.

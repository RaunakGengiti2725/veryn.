# Report schemas and analysis versions

Read `schema` before choosing a JSON decoder. To compare deep results, also
check `inputs`: the same schema can carry results from different rules or
different versions of the intermediate representation (IR).

## Schemas

Run these examples from the repository root. Set `F=fixtures/ts/f03_alt_branch_join`
and choose a new file for `$OUT`. The stats command writes its schema to
that file. `init` prints TOML. The other commands print JSON to standard output.
`$DIFF` is a file holding the output of `veryn diff $F $F --format json`.

| Marker | Kind | Command or reader | Field reference |
| --- | --- | --- | --- |
| `veryn.analysis/0` | output | `veryn analyze $F --format json` | [Deep report](#deep-report) |
| `veryn.analysis/1` | output | `veryn analyze $F --coverage --format json` | [Project report](#project-report) |
| `veryn.diff/0` | output | `veryn diff $F $F --format json` | [Comparison](diff.md) |
| `veryn.shadow/0` | output | `veryn shadow fixtures/shadow/basic --bot review-bot --format json` | [Shadow tally](shadow.md) |
| `veryn.agent-brief/0` | output | `veryn review --for-agent $DIFF --format json` | [Agent brief](review.md) |
| `veryn.links/0` | output | `veryn links fixtures/links/typescript` | [HTTP links](links.md) |
| `veryn.links-rpc/0` | output | `veryn links --rpc fixtures/links-rpc/go` | [RPC links](links.md#match-rpc-calls-and-topics) |
| `veryn-stats/1` | output | `veryn analyze $F --format json --stats-out $OUT` | [Statistics](stats.md) |
| `2.1.0` | output | `veryn analyze $F --format sarif` | [SARIF](sarif.md), `version` in `veryn-cli/src/sarif.rs` |
| `veryn.dossier/0` | internal | `veryn check --json` prints the change report and `veryn view` reads it | [Dossier fields](../crates/veryn-cli/src/check/report.rs) |
| `veryn.rollout/0` | internal | `veryn view` reads rollout evidence inside a dossier when `rollout_status` is `checked` | [Rollout assessment](../crates/veryn-render/src/map/assessment.rs) |
| `veryn.project_snapshot/1` | internal | `project_digest` hashes the project manifest | [Manifest fields](../crates/veryn-core/src/snapshot/project.rs) |
| `veryn.resolver/0` | internal | `ResolutionSettings::digest` hashes resolver settings | [Resolver fields](../crates/veryn-lang/src/resolve/settings.rs) |
| `veryn.contracts/0` | internal | `veryn_contract::parse` reads a change-contract file (no command yet) | [Contract parser](../crates/veryn-contract/src/parse.rs) |
| `schema_version = 0` | output | `veryn init $F --print` | [Policy draft](init.md), integer required by the [policy parser](../crates/veryn-verify/src/policy/parse.rs) |
| `1` | output | `veryn hooks init cursor --print` | [Cursor configuration](hooks.md), `version` in `veryn-cli/src/hook/config.rs` |

The benchmark harness writes `verynbench/0` JSON Lines independently of
the CLI. See the [benchmark results format](../benchmarks/README.md#results-format).

## Deep report

The CLI prints the deep report directly when `legacy_output_eligible()`
returns true and you omit `--coverage`. Otherwise it prints the project
report. A run in which a `[[sink]]` entry of the policy matches no call always
prints the project report, because the deep report has no place for it. [Receipts and explanations](receipts.md) and [WhyFlow](whyflow.md)
read saved deep reports. The tables list fields in JSON output order.

| Field | Meaning |
| --- | --- |
| `schema` | Selects the deep report format. |
| `analyzer` | Names the analyzer and gives its package and IR versions. |
| `inputs` | Identifies the snapshot, model and limits for this run. |
| `obligations` | Lists the checks and their verdicts. |
| `functions` | Records results by function. |
| `coverage` | Records what deep analysis covered. |
| `unknowns` | Lists gaps that prevent a conclusion. |

| Deep `inputs` field | Meaning |
| --- | --- |
| `snapshot` | Digest of the deep analysis snapshot. |
| `parser_ir_version` | Version of the IR that lowering produces. |
| `resolver_config_hash` | Resolver configuration identity, currently `none`. |
| `package_resolution_hash` | Package resolution identity, currently `none`. |
| `framework_pack_versions` | A strict file report uses an empty array (`[]`). A shared file report lists `shared-route/1`, `tree-sitter/<parser version>` and `grammar/<id>/<grammar version>`. Treat the array as a set and ignore element order. |
| `policy_version` | Digest of the policy model, distinct from its TOML schema. |
| `rule_versions` | Checker IDs, each in `name/version` form. |
| `bounds` | Limits on parsing and analysis work. |

## Project report

| Field | Meaning |
| --- | --- |
| `schema` | Selects the project report format. |
| `inputs` | Identifies project contents, policy and syntax parsers. |
| `policy_status` | Says `loaded` or `no policy`. |
| `analysis` | Contains the deep report or `null` when unavailable. |
| `coverage` | Records file coverage and [diagnostics](diagnostics.md). |
| `syntax_sinks` | Lists sink observations from syntax, not deep verdicts. |
| `syntax_guards` | Lists guard observations from syntax, not proofs. |
| `shared` | Maps repository paths to per-file results. The key is omitted when the map is empty. An entry's `report` can be `null` when `failure` is set. |

| Project `inputs` field | Meaning |
| --- | --- |
| `project_digest` | Digest of the project manifest. |
| `policy_present` | Indicates whether the project includes a policy file. |
| `policy_digest` | Identifies the policy file contents or is `null` without a policy. |
| `policy_version` | Identifies the policy model or is `null` without a policy. |
| `registry_version` | Identifies the language registry revision. |
| `parser_version` | Identifies the syntax parser release. |
| `grammars` | Maps language IDs to grammar releases. |
| `bounds` | Limits on syntax indexing work. |

## Analysis versions

| Name | Value | Definition |
| --- | --- | --- |
| `ir_version` | `2` | `IR_VERSION` in `crates/veryn-verify/src/cold.rs` |
| `summary_version` | The current value of `veryn_verify::interproc::SUMMARY_VERSION` | `crates/veryn-verify/src/interproc.rs` |

In the deep report, `analyzer.ir_version` copies `inputs.parser_ir_version`.
In a project report with deep results, read `analysis.analyzer.ir_version`
and `analysis.inputs.parser_ir_version`. Neither field appears in the
comparison, statistics or SARIF output.

Bump the IR version when a lowering change can alter analysis results for
the same input bytes. This changes the canonical inputs digest. Deep
verdicts also depend on the checkers in `inputs.rule_versions` (under
`analysis` in a project report). `veryn-verify/src/perm/verdict.rs`
defines the current checker, `perm-dataflow/0`.

`SUMMARY_VERSION` is a documented constant. Bump it whenever the meaning
of a behavior summary changes. The analyzer builds summaries in memory
for each run and never persists them or reuses them across runs. For that
reason, `BehaviorSummary` has no per-summary version field. Report inputs
also omit the version. Phase B will address per-summary version storage
and mismatch handling.

These identifiers describe components, not document formats. Source paths
in this table start at `crates/`.

| Identifier | Kind | Source |
| --- | --- | --- |
| `analyzer.version` | output | `veryn-core/src/report.rs` reads the package version (`1.0.0-preview.1`). |
| `inputs.registry_version` | output | `veryn-verify/src/cold/project.rs` sets the project registry revision to `1`. |
| `inputs.parser_version` | output | `veryn-lang/src/universal/registry.rs` sets the parser release to `0.27.2`. |
| `inputs.grammars` | output | The same registry lists each grammar's release. |
| `mapping_version` | internal | `veryn-lang/src/shared.rs` uses `1` when a mapping exists. |

## Compatibility

Change the schema string when removing or renaming a field or changing
its type or meaning. New fields that preserve existing fields can keep
the schema. Readers should ignore unfamiliar fields. Changes to input
values, verdicts or pretty printing alone do not require a new schema.
`universal_legacy_bytes` checks the bytes of legacy reports and `stats_golden_f03`
checks the statistics example.

The [canonical writer](../crates/veryn-core/src/canon.rs) uses fixed
struct field order and sorts map keys by UTF-8 bytes. It preserves array
order and writes `null` for absent values. Digests use compact
JSON without a final newline. Compact and pretty documents end in one
newline.

Add a schema row in the same change that introduces a `veryn.*/N` or
`veryn-*/N` literal under `crates/*/src`. Otherwise `docs_versions` fails.
The scan skips `veryn-git`, `veryn-daemon`, `veryn-query` and
`veryn-store/src/record` until Phase B lands.

# Reading an analysis report

Start with `schema` to identify the report format. See [schemas and
versions](versions.md) for the markers and current IR and summary versions.
For a mixed-language project, `veryn analyze` writes a project report
(`veryn_core::report::project::ProjectReport`) in JSON mode. Its `analysis`
field contains the deep report or `null`. When files take the shared
analysis route, `shared` maps their paths to per-file results. The key is
absent when no file takes that route. A shared entry's `report` can be
`null` with `failure` set, and its obligations are not part of `analysis`,
so a reader who counts only `analysis.obligations` misses them. Syntax
observations in the outer report are not verification results.

In a deep report (`veryn_core::report::Report`), read `obligations` for
the checks, then compare `coverage` and `unknowns` with the work you
expected. A resolved check says nothing about a file the analyzer skipped.

## Comparing counts

Saved outputs reuse field names across formats, so reconcile them by format:

- [Project report](versions.md#project-report): `shared` keys per-file entries by relative repository path. Each entry's `unmatched` field is an array of unmatched sink records, and `report: null` with `failure` set means the file report is absent rather than a zero count.
- [Statistics](stats.md#shared-route): `shared` uses the same relative path keys, but `unmatched` is the integer count of unmatched sink sites and `report: null` again marks an absent file report, not zero obligations. Because one unmatched site can record multiple causes, `unmatched_by_cause` can sum to more than `unmatched`.
- [Statusline](statusline.md#output-format): on a current valid report, each `unmatched` entry adds one `unknown` even when `report` is `null` after a file failure, and any file failure marks coverage incomplete rather than a pass.

## Task states

Each finding's `state` encodes a `veryn_core::task::TaskState`. The
examples below show the JSON value of that field. The two strings in the
conflict array stand for evidence IDs.

| State | JSON example | Meaning |
| --- | --- | --- |
| `Resolved` | `{"Resolved":"StaticCandidate"}` | The task has a result class. Read the class before deciding whether the check passed. |
| `Unresolved` | `"Unresolved"` | No evidence counts toward a result yet. |
| `Conflict` | `{"Conflict":["id1","id2"]}` | The sorted IDs identify items in unexplained contradictory pairs. |
| `Unknown` | `{"Unknown":["ParseError"]}` | Only unknown evidence counts. The array lists its distinct causes in sorted order. |

Unknown, Unresolved, Conflict, skipped work and unsupported work never pass.

## Evidence classes

`veryn_core::evidence::EvidenceClass` describes the result. Only the first
five rows can appear inside `Resolved` as a `veryn_core::task::ResolvedClass`.
The passing column applies to that result, not the entire project.

| Class and meaning | Counts as passing | What a reader must not conclude |
| --- | --- | --- |
| `ReproducedRegression`: An executed example failed a preserved contract on the candidate and passed on the baseline. | no | Every change in the candidate caused the failure. |
| `ReproducedViolation`: An executed example violated the contract. | no | The change introduced the violation. |
| `EstablishedUnderModel`: The property holds under the stated semantics, models and recorded assumptions. | yes | The production system is correct without those assumptions. |
| `BoundedCheckCompleted`: The check found no counterexample within its recorded bounds. | yes | The result extends beyond those bounds. |
| `StaticCandidate`: A modeled path or pattern needs confirmation. | no | An execution reproduced the issue. |
| `ConventionDeviation`: A difference from a convention is advisory and never enters aggregation. | no | The difference decides the task. |
| `Conflict`: Aggregation found contradictory results on identical inputs. | no | One item won, or an individual item had this class. |
| `Unknown`: The analyzer lacked information or ran out of time or work budget. | no | The property holds or fails. |

## Findings and identities

`veryn_core::report::Finding` combines a task with its location and any
uncertainty that reached it. The task's `id` identifies the obligation;
inside `evidence`, each item has its own ID.

| Field | Meaning |
| --- | --- |
| `slice_root` | Identifies the root function of the analysis slice. |
| `site` | Identifies a program site, such as the sink being checked. |
| `at` | Gives the source location as path, one-based line and one-based UTF-8 byte column. |
| `stable_requirement` | Supplies the requirement used with the root and site to derive the obligation ID. |
| `requirement` | Displays current bindings, with unavailable values left absent. |
| `evidence` | Lists the evidence items recorded for the obligation. |
| `taints` | Lists sources of uncertainty that reached the finding. |

The requirement fields come from `veryn_core::task::StableRequirement`
and `veryn_core::task::Requirement`.

| Field | Meaning |
| --- | --- |
| `pred` | Names the required predicate. |
| `action` | Names the operation the requirement concerns. |
| `principal_role` | Identifies the principal's role in the stable requirement. |
| `resource_binding` | Describes how the stable requirement identifies the resource. |
| `principal` | Displays the current principal value when available. |
| `resource` | Displays the current resource value when available. |
| `candidates` | Lists candidate resource values for the current requirement. |

`veryn_core::id::SemanticKey` identifies a function. A
`veryn_core::id::SiteKey` identifies a site within it.

| Field | Meaning |
| --- | --- |
| `repo_path` | Gives the repository-relative file path. |
| `qualified_symbol` | Names the symbol in its enclosing context. |
| `disambiguator` | Distinguishes symbols with the same name and path. |
| `function` | Identifies the containing function when known. |
| `kind` | Classifies the site, for example as a guard or sink. |
| `callee_hint` | Gives a name hint for the call, not a guarantee of its runtime target. |
| `ordinal` | Distinguishes occurrences of the same kind and hint in the function. |

## Evidence details

`veryn_core::evidence::EvidenceBody` describes one item's claim and scope.
Items with a different inputs digest are stale and do not count.

| Field | Meaning |
| --- | --- |
| `obligation` | Identifies the task obligation this item concerns. |
| `class` | Names the item's evidence class. |
| `checker` | Identifies the producing checker and its version. |
| `inputs_digest` | Identifies the compact analysis inputs used to compute this item. |
| `assumptions` | Lists the assumptions on which the claim depends. |
| `assumption_checks` | Records what replay observed about each checked assumption. |
| `bounds` | On evidence, describes the search space a bounded check covered, not its work budget. |
| `witness_extent` | Describes the size of a reproducing run. |
| `witness_trace` | Records functions entered and sites executed in that run. |
| `coverage` | On evidence, describes the scope of the claim. |
| `fact_origins` | Lists the guard derivations supporting a proof. |
| `path_witness` | Records a path from entry to the sink on which the required fact is definitely missing. |
| `near_misses` | Lists matching predicates, actions and principals that cover a different resource. |
| `unknown_causes` | Lists why an item is unknown. |

In `FactOrigin`, `fact` displays the established fact. In `NearMiss`,
`guard` identifies the guard site and `covers` names the resource it
actually covered. A `PathWitness` lists `steps` in path order. Each
`WitnessStep` has a `note` describing what happened at that location.

## Coverage and gaps

The top-level `functions` list contains `veryn_core::report::Function`
records. Each `key` identifies a function and its `coverage` reports
whether analysis was complete, partial or unknown.

The top-level `coverage` object is a `veryn_core::report::Inventory`.
The first list records files, not gaps. A nonempty list in any other row
or a nonempty top-level `unknowns` list indicates a coverage gap.

| Field | Meaning |
| --- | --- |
| `files` | Lists files in the inventory. |
| `skipped_files` | Lists files skipped during capture and the reasons. |
| `excluded_dirs` | Lists directories excluded from capture. |
| `unmodeled_sinks` | Lists sink sites the analyzer could not model. |
| `unknown_functions` | Identifies functions with unknown coverage. |

The separate `unknowns` list contains `veryn_core::report::Unknown` records.
Each `path` names the affected file and `cause` explains the gap. A record
can also identify a function and location. On a `veryn_core::report::Taint`,
`reached` lists the affected value labels.

## Unknown causes

`veryn_core::evidence::UnknownCause` distinguishes these reasons:

| Cause | Meaning |
| --- | --- |
| `BudgetExceeded` | A count-based work limit ran out. |
| `ContextUnsupported` | The rule needs a context predicate the analyzer does not support. |
| `DepthCap` | The byte scan or semantic nesting exceeded a depth limit. |
| `DynamicCall` | A dynamic or computed call reaches the principal or a resource. |
| `FrontendPanic` | The language frontend panicked while processing the file. |
| `GuardActionMismatch` | A guard call carries a literal action that differs from the obligation's action. |
| `InterproceduralNotSupported` | The sink lies outside the entrypoint and requires unsupported cross-function analysis. |
| `JoinApproximation` | Joining paths lost a fact without identifying a path where it is definitely missing. |
| `MayMutation` | A call not modeled as pure may change a guarded value. |
| `OpaqueCall` | A call whose behavior is opaque reaches the principal or a resource. |
| `ParseError` | Parsing produced diagnostics or failed. |
| `PromiseChain` | A promise chain goes beyond direct await handling. |
| `SkippedFile` | The obligation involves a file skipped during capture. |
| `Timeout` | A deep analysis job exceeded its wall-clock limit. |
| `UnboundResource` | The analyzer could not bind the sink's resource to a value. |
| `UnmodeledDecorator` | The policy does not model an entrypoint decorator. |
| `UnresolvedSql` | The SQL text is not a literal. |
| `UnsupportedConstruct` | A construct that lowering cannot handle reaches the obligation. |
| `UnsupportedResolution` | The resolver cannot resolve the module within the snapshot. |
| `UnsupportedSql` | The SQL extractor does not support the statement. |

## Analysis inputs

The report's `analyzer` object identifies the producer. Its `name` and
`version` identify the package, `ir_version` identifies the intermediate
representation, and `deps` lists dependency versions. The `oxc` entry
records the Oxc release.

The `inputs` object (`veryn_core::report::Inputs`) identifies the snapshot
and configuration, including active rules that matched no sites.

| Field | Meaning |
| --- | --- |
| `snapshot` | Identifies the captured input by digest. |
| `parser_ir_version` | Identifies the lowered representation used for analysis. |
| `resolver_config_hash` | Identifies the resolver configuration. |
| `package_resolution_hash` | Identifies the package resolution inputs. |
| `framework_pack_versions` | A strict file report uses an empty array (`[]`). A shared file report lists `shared-route/1`, `tree-sitter/<parser version>` and `grammar/<id>/<grammar version>`. Treat the array as a set and ignore element order. |
| `policy_version` | Identifies the policy model by digest. |
| `rule_versions` | Lists the active checker IDs and versions. |
| `bounds` | In inputs, records the analysis work limits in `veryn_core::report::Bounds`. |

| Work limit | Meaning |
| --- | --- |
| `max_transfers_per_fn` | Limits dataflow transfers per function. |
| `max_dm_states` | Caps states for the definitely-missing analysis. |
| `max_scc_iters` | Records the iteration limit for groups of mutually dependent functions. |
| `depth_cap` | Records the per-function syntax depth limit for TypeScript lowering. |
| `vn_max_rounds` | Limits value-numbering rounds. |
| `prescan_max_bytes` | Caps bytes in the preliminary scan. |
| `prescan_max_depth` | Caps nesting in the preliminary scan. |
| `prescan_max_tokens` | Caps tokens in the preliminary scan. |

# Limits and Unknown results

An `Unknown` result is never a pass. Each `Unknown` obligation carries one or more causes explaining why the analyzer could not decide. The one-line meaning of each cause is listed in [report-format.md](report-format.md#unknown-causes), and `veryn explain` prints those meanings for a single obligation.

## Unknown causes

| Cause | When it appears | What you can change |
| --- | --- | --- |
| `BudgetExceeded` | A count-based work limit (such as dataflow transfers per function, definitely-missing states, `finally` contexts, SCC iterations, or parser and lowering node budgets) ran out. | Split the function into smaller helpers with fewer branches, loops, or `finally` contexts so each function stays within the fixed analysis limits. |
| `ContextUnsupported` | A matching policy rule (`[[entrypoint]]`, guard, sink, loader, or `[[non_guard]]`) names one or more `context` predicates, which this version does not evaluate. | Remove the `context` predicate from the rule in `policy.toml` only if your property does not depend on it; otherwise the obligation stays `Unknown` in this version. |
| `DepthCap` | The preliminary byte scan exceeded its bracket-nesting, token, or chain limit, or TypeScript lowering exceeded the per-function syntax depth cap. | Flatten deeply nested expressions or blocks, and split a very long single statement, expression or class body into smaller ones. |
| `DynamicCall` | A computed call target, dynamic code evaluation, or `await` on an unmodeled thenable reaches the principal, resource, or sink. | Call the guard, loader, or sink directly by its statically imported or local function name instead of through a computed property or callback variable. |
| `FrontendPanic` | The language frontend panicked while parsing or lowering the file, and the worker caught the unwind. | Nothing in this version; the obligation stays Unknown. |
| `InterproceduralNotSupported` | A sink lies at module top level or in a function that no `[[entrypoint]]` rule matches, or a cross-function call cannot be summarized. | Add an `[[entrypoint]]` rule in `policy.toml` matching the handler (see [policy-entrypoints.md](policy-entrypoints.md)), or move the guard and sink into the matched entrypoint. |
| `JoinApproximation` | Merging control-flow paths in the MUST analysis lost the required fact, while the definitely-missing pass found no path that lacks it and no taint explained the loss. | Simplify the branching structure so each path to the sink establishes the guard directly on the same value before the join. |
| `MayMutation` | A `[[non_guard]]` call not marked pure may mutate a guarded value along a path between the guard and the sink. | Mark the `[[non_guard]]` rule pure in `policy.toml` only if the function does not mutate the guarded value, or call the guard after the mutating call. |
| `OpaqueCall` | A call whose target has no matching policy rule or summary reaches the principal, resource, or sink. | Model the callee in `policy.toml` as a guard, loader, sink, or pure `[[non_guard]]` if it fits one of those roles, or call the modeled function directly by its imported name. |
| `ParseError` | Parsing produced syntax or semantic diagnostics, or the parser could not read the file exactly: a carriage return not followed by a line feed (and U+2028, U+2029 or U+0085 in grammars that treat them as line breaks), Python indentation the grammar may misread, or Kotlin statements joined across a block comment. | Fix the syntax error, and use LF or CRLF line endings. |
| `PromiseChain` | Not emitted by this version's analyzers; reports from other tools or versions may carry it. | Nothing in this version; the obligation stays Unknown. |
| `SkippedFile` | The obligation involves a file skipped by capture or the frontend because it exceeded `prescan_max_bytes`, was not valid UTF-8, or used an unsupported extension. | Keep the file valid UTF-8 and below `prescan_max_bytes`, and use a supported source extension (`.ts`, `.mts`, or `.cts` for deep TypeScript analysis). |
| `Timeout` | Not emitted by this version's analyzers; reports from other tools or versions may carry it. | Nothing in this version; the obligation stays Unknown. |
| `UnboundResource` | The sink's resource argument could not be bound to a tracked value, such as a missing argument, a non-literal SQL parameter array, or a SQL statement missing its key column or using an unsupported marker. | Pass the resource directly in the configured argument slot, and for SQL sinks pass parameters as an inline array literal with a supported placeholder (`$1`, `?`, or `%s` in Python Postgres) for the key column. |
| `UnmodeledDecorator` | A TypeScript function or class method carries one or more decorators, which the policy does not model in this version. | Nothing in this version; the obligation stays Unknown. |
| `UnresolvedSql` | A SQL sink's query argument is not a compile-time string literal, such as an interpolated template string or a variable built at run time. | Write the SQL statement as a plain string literal at the sink call and pass dynamic values through the parameter array. |
| `UnsupportedConstruct` | A language construct that lowering does not support (such as computed member writes, spread or named arguments, destructuring, generators, or unmodeled control flow) reaches the obligation. | Rewrite the path to the sink with plain assignments, explicit positional arguments, and direct control flow. |
| `UnsupportedResolution` | An `[[entrypoint]]` `symbol` rule matches multiple sibling functions without a `disambiguator`, multiple entrypoint rules assign conflicting principal roles, or a module import or export cannot be resolved within the snapshot. | Add `disambiguator` to sibling-closure rules in `policy.toml` (see [policy-entrypoints.md](policy-entrypoints.md)), give each entrypoint a single principal role, and use relative imports within the repository. |
| `UnsupportedSql` | The SQL sink uses an unsupported dialect (`generic` or `mysql`), invalid SQL syntax, an unsupported statement shape, a parameter array length that does not match the placeholders, or an `INSERT` target without `parent_key`. | Use `dialect = "postgres"` or `dialect = "sqlite"` with a single supported `SELECT`, `INSERT`, `UPDATE`, or `DELETE` statement whose parameter array matches its placeholders, and set `parent_key` for `INSERT` sinks. |

## Syntax-only sinks

`Unknown(UnsupportedLanguage)` is the state of a sensitive call that the policy matches in a file with syntax-only coverage. In this version that covers the other 15 pinned grammars, and TypeScript, JavaScript, TSX and Python outside deep analysis. Deep analysis covers TypeScript, JavaScript, TSX and Python, each only for a project with policy.toml. On JavaScript and TSX, a guard defined in a JavaScript or TSX file of the analyzed project does not bind yet; on Python, a relatively imported guard is not modeled; on all three, a row loader is not modeled. Those obligations stay Unknown. In JSON reports it is encoded as `{"Unknown":["UnsupportedLanguage"]}` and appears under `syntax_sinks`. What you can change: nothing in this version.

A relative policy module (for example ./auth) is matched against each importer's own import string, not against one project file, so a same-named function in another directory imported as ./auth is trusted as the guard.

## What Unknown does not mean

- It does not mean that the property fails.
- It is never aggregated as passing.
- veryn. never calls code safe, secure, verified or proven.

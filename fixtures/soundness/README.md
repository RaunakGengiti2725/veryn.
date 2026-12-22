# Paired soundness corpus (S1)

Inert input for static analysis only. Nothing here is executed, and none of the
sources import a real library or contact a real service. The shared model, the
field meanings and the evidence rules are the same as in
[the conformance corpus](../conformance/README.md).

The conformance corpus has one case per scenario. This corpus measures whether
a verdict survives small, meaning-preserving changes to the code around the
checker and the sink. Each case takes one conformance family body (context C0)
and applies exactly one context rule. Every case copies its family's `feature`,
`expected`, `causes` and `evidence` exactly, so a context never changes the
expected outcome.

The corpus binds JavaScript, Python, TypeScript and TSX across contexts C0 to C8.
JavaScript uses the TypeScript cases with types removed. The two front ends
share much of their lowering, so the JavaScript credible negatives are not
independent of the TypeScript lanes.

The `tree-sitter/tsx` and `tree-sitter/typescript` lanes run
byte-identical case bodies, so their credible negatives are not independent
trials. Python uses a different front end from `oxc/typescript`, but contexts
within a family are still correlated.

## Files

- `scenarios.toml` lists every case and is the only place that states
  expected outcomes.
- `javascript/cases.js` contains the generated functions without types.
- `javascript/bindings.toml` records their module paths and sink positions.
- `typescript/cases.ts` holds one exported function per case.
- `typescript/bindings.toml` binds every case id to its function and sink.
- `python/cases.py` holds one function per case.
- `python/bindings.toml` binds each case id to its Python function and sink.
- `tsx/cases.tsx` appends the inert JSX declaration from the conformance TSX
  file to the generated TypeScript source.
- `tsx/bindings.toml` copies the TypeScript bindings with a TSX header,
  grammar and source filename.
- `matrix.tsv` is the measured result of every lane on every case.

The generator builds the first nine files from the conformance corpus.
Do not edit them by hand. Regenerate them with
`VERYN_BLESS_SOUNDNESS=1 cargo test -p veryn-verify --test soundness_corpus
soundness_sources_are_generated`, then rerun without the variable. Regenerate
`matrix.tsv` with `VERYN_BLESS_SOUNDNESS_MATRIX=1 cargo test -p veryn-verify
--test soundness_corpus soundness_matrix_file_is_current`, then rerun without
the variable.

## Context rules

The generator starts with the family's signature, then applies one rule. "Sink line"
means the `publish(...)` or `db.execute(...)` line. A parameter that a context
adds goes at the end except in C8. The principal stays at parameter 0.
The table shows the TypeScript and TSX forms.

| Context | Rule |
| --- | --- |
| C0 | The family body, unchanged. |
| C1 | The body after its leading load lines is wrapped in `{` and `}`, indented one level. |
| C2 | Parameter `flag: boolean` is appended, and the body after its leading load lines is wrapped in `if (flag) {` and `}`. |
| C3 | Parameter `skip: boolean` is appended, and `if (skip) {`, `return;`, `}` are the first three lines of the body. |
| C4 | `const target: Document = <resource>;` is inserted immediately before the sink line, at its indentation, and the sink becomes `publish(target);`. The `alias` family first renames its own `target` to `first`. |
| C5 | Parameter `channels: readonly string[]` is appended, and only the sink line is wrapped in `for (const _channel of channels) {` and `}`. |
| C6 | Every checker call `requirePublisher(` becomes `ensurePublisher(`, the renamed import of the same checker. |
| C7 | Parameter `skip: boolean` is appended, and `if (skip) {`, `return;`, `}` are inserted immediately before the sink line, at its indentation. |
| C8 | Parameter `note: string` is inserted directly after the principal. The body is unchanged. |

Python uses the same contexts with these forms:

- C0 keeps the original body. Python has no bare block, so C1 uses `if True:`
  and C2 uses `if flag:`. If the engine does not fold `True`, the suites have
  the same shape. Python scopes local names per function, so a suite cannot
  create a block-scoped shadow.
- C3 and C7 use `if skip:` with an indented `return` at entry and before the
  sink, respectively.
- C4 assigns `target = <resource>` before `publish(target)`. C5 wraps the
  sink in `for _channel in channels:`.
- C6 replaces `require_publisher` with `ensure_publisher`. C8 inserts `note`
  immediately after `user`.

Exclusions:

- C4 excludes the SQL and loader families, whose sink forms are fixed, and
  `distinct_join`, which already declares `target`.
- C5 excludes `stable_loop` and `loop_rebound`, which are already loops, and
  `straight`, whose C5 case would equal `stable_loop` C0.
- C6 excludes `imported_check`, which already uses the renamed import;
  `straight`, whose C6 case would equal `imported_check` C0; `dynamic_call`,
  which has no named checker call; `shadowed_check`, which declares its own
  `requirePublisher`; and `stable_loop`, whose C6 case would equal
  `imported_check` C5.

A control that a context excludes is dropped from that context's control list,
with two substitutions. Where an excluded control equals another case, the
control is that equal case instead:

- `straight` in C5 becomes `stable_loop_c0`, and `straight` in C6 becomes
  `imported_check_c0`;
- `stable_loop` in C6 becomes `imported_check_c5`.

These are the only controls outside their own context.

Contexts never add, move or remove a checker call.

## Ids and exports

A case id is `<family>_c<k>`, for example `wrong_resource_c4`. Python uses the
case id as the function name. The TypeScript and TSX export is the
family's export plus `C<k>`, for example `wrongResourceC4`. Each case's controls
are its family's controls in the same context, apart from the substitutions
above.

## Measurement

Expected outcomes are copied from the family and frozen before the first
measured run. A disagreement between an expected and an observed outcome is a
recorded finding, never an edit to a case or its expectation.

A negative case counts toward the soundness bound only when every one of its
positive controls was established on the same lane. A lane that never
establishes a positive therefore gives no soundness bound, however many
negatives it reports.

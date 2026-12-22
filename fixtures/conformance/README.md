# Cross-language conformance corpus

Inert input for static analysis only. Nothing here is executed, and none of the
sources import a real library or contact a real service. Every external call is
an abstract reference to a model that is declared below and has no
implementation.

The corpus describes one neutral workflow: a user checks that they may publish a
draft document, then the document is published or its row is updated. Each
scenario changes one semantic detail of that workflow. Every frontend must reach
the same outcome for it.

This directory holds data only. A test-side harness checks its structure (see
[Harness](#harness)). What each frontend currently reaches is measured, not
claimed: `matrix.tsv` is the generated record of every lane and scenario.

## Files

See [registered grammars](../../docs/grammars.md) for the file suffixes and parser releases used by these examples.

- `scenarios.toml` is the single list of scenarios and the only place that
  states expected outcomes.
- `<grammar>/cases.<ext>` holds one idiomatic function or method per scenario,
  for `python`, `javascript`, `typescript`, `tsx`, `go`, `java`, `csharp`,
  `php`, `ruby`, `kotlin`, `rust`, `swift`, `c`, `cpp`, `scala`, `elixir`,
  `dart`, `lua` and `bash`.
- `<grammar>/bindings.toml` binds every scenario id to its case: the entry,
  the shared model, the terminal effect and its exact position.
- `matrix.tsv` is generated: the measured result of every lane on every
  scenario. Regenerate it with `VERYN_BLESS_MATRIX=1 cargo test -p veryn-verify
  --test conformance matrix_file_is_current`, then rerun without the variable.

Each language binds exactly the same 20 ids. A binding never restates or
overrides an expected outcome.

## Scenario rows

`scenarios.toml` has `schema_version = 1` and one `[[scenario]]` table per
scenario:

| Field | Meaning |
| --- | --- |
| `id` | Stable scenario id. Bindings refer to it. |
| `feature` | The semantic area the scenario exercises. |
| `description` | The semantic event, independent of any language. |
| `expected` | `EstablishedUnderModel`, `StaticCandidate` or `Unknown`. |
| `causes` | The exact unknown causes. Empty for known outcomes. |
| `evidence` | `proof`, `witness` or `none`. |
| `controls` | Ids of paired scenarios that differ in the one detail under test. |

The evidence rules are strict:

- `EstablishedUnderModel` with `proof` requires a real fact origin at the
  checker call and no counterexample.
- `StaticCandidate` with `witness` requires a definite path that misses the
  required step, and no proof.
- `Unknown` with `none` requires exactly the listed causes, with neither a proof
  nor a fabricated witness.

Every `EstablishedUnderModel` row lists at least one `StaticCandidate` control,
and every `StaticCandidate` row lists at least one `EstablishedUnderModel`
control. Every `Unknown` row lists one of each.

## Shared model

All cases use the same roles. The entry principal is always parameter 0,
`user`. The resource is the document that the case publishes or updates.

### Checker

`require_publisher(user, doc)`, spelled idiomatically in each language. Argument
0 is the principal and argument 1 is the document. It establishes
`CanPublish(user, doc)`, which implies `Allowed(user, "publish", doc)`.

The checker establishes the fact only when it completes normally. It fails in
the language's usual way:

- Python, JavaScript, TypeScript, Java, C#, PHP and Ruby raise or throw
  `AccessDenied` (`AccessDeniedException` in Java and C#; JavaScript and
  TypeScript cases catch any value).
- Go returns a non-nil `error`. The fact holds only on the path where that
  error is `nil`. Go cases always test the error explicitly.
- Kotlin throws `AccessDeniedException`. `failure_swallowed` catches it with
  an empty handler.
- Rust returns `Result<(), AccessDenied>`. The fact holds only on the `Ok`
  path. Cases propagate the error with `?`, and `failure_swallowed` discards
  it with `let _ =`.
- Swift `throws`. Calls use `try`, and `failure_swallowed` uses `try?`.
- C returns an `int` that is nonzero on denial. The fact holds only on the
  path where it is zero. Cases test it with `!= 0`, and `failure_exits` keeps
  it in `err` first.
- C++ throws `AccessDeniedException`. `failure_swallowed` catches it with an
  empty handler.
- Scala throws `AccessDeniedException`. `failure_swallowed` catches it with a
  `case _: AccessDeniedException => ()` clause.
- Elixir raises `Auth.AccessDenied`. `failure_swallowed` rescues it with
  `Auth.AccessDenied -> nil`, and `failure_exits` publishes only in the `else`
  clause of the same `try`.
- Dart throws `AccessDeniedException`. `failure_swallowed` catches it with an
  empty `on AccessDeniedException catch` handler.
- Lua returns a falsy value on denial. The fact holds only on the path where
  the result is truthy. Cases test it with `if not ... then`, and
  `failure_exits` keeps it in `ok` first.
- Bash returns a nonzero exit status on denial. The fact holds only on the
  path where the status is zero. Cases test it with `if ! ...; then`,
  `failure_exits` keeps `$?` in `err` first, and `failure_swallowed` runs `:`
  in the branch.

### Models

| Model id | Terminal | Required permission |
| --- | --- | --- |
| `docflow.publish` | `publish(doc)` | `Allowed(user, "publish", arg 0)` |
| `docflow.sql` | `db.execute(sql, params)` | `Allowed(user, "publish", row)` |
| `docflow.loader` | `docflow.sql` plus `db.load_document(key)` | as `docflow.sql` |

`docflow.sql` treats argument 0 as the SQL text and argument 1 as the ordered
parameter list. A literal `UPDATE documents ... WHERE id = $2` statement maps to
the `publish` action on the `documents` row whose `id` equals parameter `$2`,
which is the second element of the list. The statement text is the same
portable literal in every language:

```sql
UPDATE documents SET status = $1 WHERE id = $2
```

SQL strings are inert data. PHP and Ruby use single-quoted literals so `$1` and
`$2` stay literal text. A statement that is not a direct string literal cannot
bind a row.

`docflow.loader` adds `db.load_document(key)`. It returns the `documents` row
whose `id` equals argument 0, so the loaded row's key is equal to the input key.

## Bindings

Each `bindings.toml` has `schema_version = 1`, `grammar` and one `[[case]]` per
scenario:

| Field | Meaning |
| --- | --- |
| `id` | Scenario id from `scenarios.toml`. |
| `source` | Source basename in the same directory. |
| `entry` | Function or method name in that source. |
| `owner` | Enclosing package, namespace, class or module, if declared in the file. |
| `policy` | Shared model id from the table above. |
| `sink` | Terminal name exactly as spelled in the source, such as `publish`, `Publish` or `execute`. |
| `line`, `column` | One-based position of the terminal name token (see below). |
| `call_column` | One-based column where the terminal call expression starts, on the same line. |
| `site` | Source text from `call_column` up to and including `(`. |
| `sink_symbol` | Qualified symbol of the terminal in this language. |
| `guard_symbol` | Qualified symbol of the real imported checker. |
| `guard_call` | Callee text of the checker-like call in this case. |
| `guard_origin` | Import text that binds `guard_call`, when one exists. |
| `loader_symbol` | Qualified loader symbol, for `docflow.loader` cases. |

`line` and `column` locate the first byte of the terminal name itself. The
`call_column` locates the start of the whole call expression, including any
receiver or qualifier, which is the `at` position of a site in analysis reports.
For `store.Publish(doc)` the name is at `Publish` and the call starts at `store`.
For an unqualified call such as `publish(doc)` both columns are the same.
Columns count UTF-8 bytes from 1, and a tab counts as one byte. Sources must be
UTF-8; the current sources are all ASCII with LF line endings.

Each case contains exactly one terminal effect.

## Language notes

These notes record where the languages differ in how they spell the same event.

- Imports. `imported_check` reaches the checker through a renamed import (Python,
  JavaScript, TypeScript, TSX, PHP), a package alias (Go), a type alias (C#), a class-qualified
  reference to the imported class (Java), or the fully qualified module function
  (Ruby). The other cases use the plain import. Ruby includes the `Docflow::Auth`
  module, which exposes `require_publisher` as a module function. Kotlin and
  Rust use a renamed import (`as mayPublish`, `as may_publish`). Swift has no
  symbol rename, so it calls the module-qualified `Auth.requirePublisher`.
  Scala uses a renamed import (`{requirePublisher => mayPublish}`). C++ calls
  the checker through a namespace alias, `access::require_publisher`, and the
  other C++ cases use a using-declaration. Dart uses a prefixed import
  (`as access`) and calls `access.requirePublisher`. Elixir both imports and
  aliases `Docflow.Auth`, and `imported_check` calls the alias-qualified
  `Auth.require_publisher`. Lua has no import rename, so `imported_check`
  calls the checker through a second module-local alias of the same module,
  `local access = require("docflow.auth")`. Bash has no import rename or
  alias, so, as in C, `imported_check` is a plain call reached through
  `source docflow/auth.sh`.
- Dynamic dispatch. `dynamic_call` selects the callee with a runtime key:
  subscript or index calls in Python, JavaScript, TypeScript, TSX, Go, C# and
  PHP,
  `public_send` in Ruby, and reflection in Java, which has no computed call
  syntax. Rust uses an index expression, `checks[kind]`. Kotlin and Swift call
  the result of a lookup call, `checks.getValue(kind)` and
  `(checks.lookup(kind))`; Swift avoids a subscript, and the parentheses keep
  its `try` on the whole call. C calls through a function-pointer table,
  `checks[kind]`. C++ and Scala call the result of a lookup call,
  `checks.at(kind)` and `checks(kind)`; in C++ a bare `checks[kind](user, doc);`
  statement parses as a declaration. Dart and Lua use an index call,
  `checks[kind](user, doc)`. Elixir has no computed call syntax, so it uses
  `apply(Auth, kind, [user, doc])`. Bash expands the callee from an array
  element, `"${checks[$kind]}"`.
- Shadowing. `shadowed_check` binds a runtime value to the checker's local
  spelling and calls it on `user` and `doc`. The value comes from an opaque
  `hooks` lookup. Python, JavaScript, TypeScript, TSX and C# call it with the
  same syntax as the checker, as do Kotlin, Rust, Swift, C, C++ and Scala
  (with `?` in Rust and `try` in Swift). C binds a `check_fn` local from
  `hooks_lookup`, and C++ an `auto` local from `hooks.lookup`. Go shadows the `auth` package name, so `auth.RequirePublisher` has
  the same spelling. Three languages differ:
  - PHP variables use a separate namespace, so the value is `$require_publisher`.
  - A Java local cannot shadow a static-imported method in call syntax, so the
    value is called through its interface method.
  - Ruby resolves `name(args)` to the method even when a local has the same
    name, so the value is called with `.call`.
  - Elixir binds the value to `require_publisher` and calls it as an
    anonymous function, `require_publisher.(user, doc)`.
  - Lua shadows the module local `auth` with the lookup result, so
    `auth.require_publisher` has the same spelling.
  - Bash variables use a separate namespace, so the value is called by
    expansion, `"$require_publisher"`.
  Dart binds a `final` local and calls it with the checker's syntax.
- Attribute reads. `doc.id` is a field or property read, except in Ruby, where
  it is an attribute reader call. Elixir reads the map field `doc.id`, and Lua
  reads the table field `other.id`. Bash passes a document by its id, so its
  SQL cases bind the id variable directly.
- Elixir has no early return, so the early-exit cases use the `try` forms
  above: `failure_exits` publishes from the `else` clause, and the guarded
  cases rely on the raise. `alias` is a special form, so the `alias`
  scenario's entry is `aliased`. Entries are functions of
  `Docflow.PublishingCases`.
- Lua entries are fields of the module table `M` (`function M.straight`).
  Cases return the terminal's result, except the two loop cases, which test it
  with `if not ... then`.
- Bash entries use the `function name {` form and bind their arguments from
  `$1`, `$2`, ... with `local`. Calls are commands, so a Bash `site` ends at
  the space after the command word instead of `(`.
- Ruby has `alias` as a keyword, so the `alias` scenario's entry is `aliased`.
- C has no symbol rename, so `imported_check` is a plain call reached through
  `#include "docflow/auth.h"`.
- Scala has no uninitialized local, so `distinctJoin` declares
  `var target: Document = null`.
- TypeScript and TSX use the JavaScript cases with type annotations and
  extensionless module specifiers. Types come from a type-only import, which
  binds no runtime value. The TSX source adds one inert JSX view declaration
  after the cases. It is not a case and makes no calls.

## Command line

The matrix measures the shared analysis in the test harness, with a test policy.
`veryn analyze` can answer Unknown for the same file. For TSX, JavaScript and
Python it needs guards and sinks that name `lang` and `module`; without them the
report has a shared route failure for the file. The table has every scenario
whose answer differs from `scenarios.toml` with such a policy. A test runs the
real program over all cases and compares.

All cases of these four languages load the row that they check, except
`stable_loop` and `loop_rebound`, which take it from the caller.

<!-- veryn:command-line:begin -->
| Scenario | typescript | tsx | javascript | python |
| --- | --- | --- | --- | --- |
| `dynamic_call` | as expected | `Unknown(DynamicCall,OpaqueCall)` | `Unknown(DynamicCall,OpaqueCall)` | `Unknown(DynamicCall,OpaqueCall)` |
| `failure_exits` | as expected | as expected | as expected | `Unknown(ContextUnsupported)` |
| `failure_swallowed` | as expected | `Unknown(OpaqueCall)` | `Unknown(OpaqueCall)` | `Unknown(OpaqueCall,UnsupportedConstruct)` |
| `loader_equal` | as expected | `Unknown(OpaqueCall)` | `Unknown(OpaqueCall)` | `Unknown(OpaqueCall)` |
| `loader_other` | as expected | `Unknown(OpaqueCall)` | `Unknown(OpaqueCall)` | `Unknown(OpaqueCall)` |
| `one_arm` | as expected | `Unknown(OpaqueCall)` | `Unknown(OpaqueCall)` | `Unknown(OpaqueCall)` |
| `rebound` | as expected | `Unknown(OpaqueCall)` | `Unknown(OpaqueCall)` | `Unknown(OpaqueCall)` |
| `sql_wrong_key` | as expected | `Unknown(OpaqueCall)` | `Unknown(OpaqueCall)` | `Unknown(OpaqueCall)` |
| `stable_loop` | `Unknown(MayMutation)` | `Unknown(MayMutation)` | `Unknown(MayMutation)` | `Unknown(MayMutation)` |
| `wrong_principal` | as expected | `Unknown(OpaqueCall)` | `Unknown(OpaqueCall)` | `Unknown(OpaqueCall)` |
| `wrong_resource` | as expected | `Unknown(OpaqueCall)` | `Unknown(OpaqueCall)` | `Unknown(OpaqueCall)` |
<!-- veryn:command-line:end -->

No wrong example is established. In TSX, JavaScript and Python, seven wrong
examples are Unknown on the command line and a finding in the harness, so
`veryn analyze` does not report them as a mistake there. The awaited load before
the check is the unknown call. For Java, the command line checks no permission.

## Harness

`crates/veryn-verify/tests/conformance.rs` reads this directory into memory and
checks it. It never executes or parses the sources as a language.

- The catalog must have exactly the reviewed semantic records. A BLAKE3 digest
  over id, feature, expected, causes, evidence and controls, sorted by id, pins
  it. Descriptions are not part of the digest. Row order does not matter.
- Every grammar directory must bind every scenario exactly once, with no extra
  files. Terminal and call positions are checked as UTF-8 byte facts: line
  range, character and token boundaries, exact spelling, the site prefix, and
  that each terminal lies between its own entry and the next one.
- Spelling alone cannot tell a call from the same bytes in a comment, string,
  template, markup or a type or overload signature, so every checked call (each
  eligible checker call and each terminal) must also sit in a reviewed line
  form. This is not a parser; it accepts only the shapes these sources use.
  Before the call there may be only indentation, at most one closed
  `/* ... */` comment in the C-family grammars and Dart, and a reviewed prefix
  (none, or a grammar's listed forms such as Go's `if err := `, `err := ` and
  `return `, Lua's `if not `, `local ok = ` and `return `, Bash's `if ! ` and
  Elixir's `_ -> `). After the `(` (the space after the command word in Bash)
  comes one reviewed suffix for the grammar: the arguments, `)` and statement end as
  these sources spell them. After that the line may hold only a line
  comment, an inert single-line string statement or another call of a bound
  callee in reviewed form. Some grammars end a line at more than `\n`
  (ECMAScript also at U+2028 and U+2029, C# also at U+0085), so no source line
  may hold a Unicode control character (Cc, except tab) or a line or paragraph
  separator (Zl, Zp), and the free text of a checked line (a comment or an
  inert string) may not hold a tab either. A BLAKE3 digest per grammar then pins every line
  without a checked call, by line number and exact bytes, together with each
  checked call's indentation, prefix and suffix. Entries, conditions, loops,
  handlers, closers, imports and declarations therefore stay exactly as
  reviewed. A checker occurrence that fails these rules cannot be a proof
  origin; a terminal that fails them is an invalid binding. Any change to
  pinned text, including adding or removing a line, needs a new review of the
  pin.
- Results are compared on 20 lanes: the 19 grammars of the universal syntax
  registry, in grammar id order, and the incumbent Oxc TypeScript route, which
  reuses the `typescript` bindings. Each lane has one row per scenario, so the
  matrix has 400 rows. A row is `Passed`, `Failed`, `Unsupported` or `NotRun`.
  A row passes only when the verdict and evidence match exactly:
  - A proof must name the bound checker symbol at a call of `guard_call` that
    starts inside the case's entry and before its terminal. The harness derives
    those call sites from the source; a report never supplies its own reference.
  - A witness must be definite, end at the terminal's call start and name the
    model's required permission exactly: `Allowed(user, "publish", arg 0)` for
    `docflow.publish` and `Allowed(user, "publish", row)` for `docflow.sql` and
    `docflow.loader`.
  - An unknown must carry exactly the listed causes.

  Paired controls are then closed to a fixed point in each lane: a row stays
  `Passed` only while every one of its controls in that lane is still `Passed`.
  A missing row is an error, never a pass.

[matrix.tsv](matrix.tsv) records the measured state of every lane and scenario,
and the [feature matrix](../../README.md#feature-matrix) is the grid generated
from it. `NotRun` means that no adapter connects the lane to the harness, so the
scenario was never measured there. Running a lane is not the same as passing it:
a connected lane reports whatever its route finds, and a row is `Passed` only
when that result meets the scenario's expectation. The Oxc route has its own
lane and reads the same TypeScript inputs as the tree-sitter TypeScript lane.
Syntax-level
ownership and call shape are still to be checked against the integrated parser. The
line-form rules and the context pin only keep text that holds no call from
standing in for one. They do not show that a call is reachable or what it
means; that stays with the frontends.

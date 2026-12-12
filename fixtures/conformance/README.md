# Cross-language conformance corpus

Inert input for static analysis only. Nothing here is executed, and none of the
sources import a real library or contact a real service. Every external call is
an abstract reference to a model that is declared below and has no
implementation.

The corpus describes one neutral workflow: a user checks that they may publish a
draft document, then the document is published or its row is updated. Each
scenario changes one semantic detail of that workflow. Every frontend must reach
the same outcome for it.

This directory holds data only. No harness reads it yet, and nothing here claims
that any frontend currently reaches the expected outcomes.

## Files

- `scenarios.toml` is the single list of scenarios and the only place that
  states expected outcomes.
- `<grammar>/cases.<ext>` holds one idiomatic function or method per scenario,
  for `python`, `javascript`, `go`, `java`, `csharp`, `php` and `ruby`.
- `<grammar>/bindings.toml` binds every scenario id to its case: the entry,
  the shared model, the terminal effect and its exact position.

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

- Python, JavaScript, Java, C#, PHP and Ruby raise or throw `AccessDenied`
  (`AccessDeniedException` in Java and C#; JavaScript cases catch any value).
- Go returns a non-nil `error`. The fact holds only on the path where that
  error is `nil`. Go cases always test the error explicitly.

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
Columns count UTF-8 bytes from 1, and a tab counts as one byte. All sources are
ASCII with LF line endings.

Each case contains exactly one terminal effect.

## Language notes

These notes record where the languages differ in how they spell the same event.

- Imports. `imported_check` reaches the checker through a renamed import (Python,
  JavaScript, PHP), a package alias (Go), a type alias (C#), a class-qualified
  reference to the imported class (Java), or the fully qualified module function
  (Ruby). The other cases use the plain import. Ruby includes the `Docflow::Auth`
  module, which exposes `require_publisher` as a module function.
- Dynamic dispatch. `dynamic_call` selects the callee with a runtime key:
  subscript or index calls in Python, JavaScript, Go, C# and PHP,
  `public_send` in Ruby, and reflection in Java, which has no computed call
  syntax.
- Shadowing. `shadowed_check` binds a runtime value to the checker's local
  spelling and calls it on `user` and `doc`. The value comes from an opaque
  `hooks` lookup. Python, JavaScript and C# call it with the same syntax as the
  checker. Go shadows the `auth` package name, so `auth.RequirePublisher` has
  the same spelling. Three languages differ:
  - PHP variables use a separate namespace, so the value is `$require_publisher`.
  - A Java local cannot shadow a static-imported method in call syntax, so the
    value is called through its interface method.
  - Ruby resolves `name(args)` to the method even when a local has the same
    name, so the value is called with `.call`.
- Attribute reads. `doc.id` is a field or property read, except in Ruby, where
  it is an attribute reader call.
- Ruby has `alias` as a keyword, so the `alias` scenario's entry is `aliased`.

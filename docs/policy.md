# `policy.toml` reference

Put `policy.toml` at the root of the directory you pass to `veryn analyze`.
You state what the calls in your project mean. veryn does not check that a
guard does what you say it does. Results hold only under that policy.
`Unknown` never counts as a pass. See [analysis limits](limits.md) for
context, import matching and language coverage.

## Complete example

These are the two input files in [f01_login_vs_admin](../fixtures/ts/f01_login_vs_admin).
The policy describes `requireLogin` as a check for authentication.

`policy.toml`:

```toml
schema_version = 0

[[entrypoint]]
match = { file = "src/workspace.ts", export = "updateWorkspace" }
principal = "param:0"

[[guard]]
callee = { import = "./auth", name = "requireLogin" }
kind = "async_throws"
establishes = { pred = "Authenticated", args = ["arg:0"] }

[[sink]]
callee = { import = "./db", name = "db", method = "query" }
sql_arg = 0
params_arg = 1
dialect = "postgres"

[sink.tables.workspaces]
key = "id"
action_for = { UPDATE = "update", DELETE = "delete" }
```

`src/workspace.ts`:

```ts
import { requireLogin } from "./auth";
import { db } from "./db";

export async function updateWorkspace(user, ws, name) {
  await requireLogin(user);
  await db.query("UPDATE workspaces SET name = $1 WHERE id = $2", [name, ws.id]);
}
```

## Top level

Write the version before any sections. Repeat a `[[section]]` for each
entry. Use one rule per callee. veryn rejects unknown keys and duplicate rules.

| Key | Presence | Value |
| --- | --- | --- |
| `schema_version` | required | Integer `0`. |
| `entrypoint` | optional | Array of entrypoint tables. |
| `guard` | optional | Array of guard tables. |
| `implies` | optional | Array of implication tables. |
| `predicate` | optional | Array of predicate tables. |
| `loader` | optional | Array of loader tables. |
| `non_guard` | optional | Array of non-guard tables. |
| `sink` | optional | Array of explicit or SQL sink tables. |

Indices and counts are integers from 0 through 4294967295. Positions start
at zero. Write `N` in a role as decimal digits without leading zeros.
If you give an `arity`, every argument index must be smaller than that count.

An identifier starts with an ASCII letter or `_`, followed by ASCII letters,
digits or `_`. A field name also allows `$` anywhere. An action name uses
one or more ASCII letters, digits or characters from `_.:-`.
Context lists contain distinct nonempty strings. `[]` means no context.

## Imported callee

Use this table for `callee` in any rule that takes one.
For example, `db.query` in the complete policy uses `db` as the name and
`query` as the method.

| Key | Presence | Value |
| --- | --- | --- |
| `import` | required | Nonempty module string. |
| `name` | required | Imported name, written as a field name. |
| `method` | optional | Method on that import, written as a field name. |

## Language callee

Guards and explicit sinks also accept this alternative to an imported callee.
Use one form, never a mix. A spelling alone does not prove what a call does.

| Key | Presence | Value |
| --- | --- | --- |
| `lang` | required | Registered grammar ID, for example `python`. |
| `name` | required | A single call name in that grammar, not a qualified path. |
| `module` | optional | Nonblank module string without control characters. |

```toml
[[sink]]
callee.lang = "python"
callee.name = "save"
callee.module = "store"
action = "update"
resource = "arg:0"
```

## entrypoint

An entrypoint names a function and identifies the principal acting in it.
Choose exactly one of `export` and `symbol`. See [policy entrypoints](policy-entrypoints.md)
for sibling functions.

| Key | Presence | Value |
| --- | --- | --- |
| `match` | required | Function selector table. |
| `match.file` | required | Repository-relative file path. |
| `match.export` | one of | Nonempty export name instead of `symbol`. |
| `match.symbol` | one of | Nonempty symbol instead of `export`. |
| `match.disambiguator` | optional | Sibling index, only with `symbol`. |
| `principal` | required | `param:N` or `param:N.field`. |
| `principal_id` | optional | `param:N` with one to four fields, starting with `principal`. See [Rows of the caller](#rows-of-the-caller). |
| `context` | optional | Context list. |

```toml
[[entrypoint]]
match.file = "src/workspace.ts"
match.symbol = "updateWorkspace"
match.disambiguator = 0
principal = "param:0"
principal_id = "param:0.id"
context = []
```

## guard

A guard states which fact a successful call establishes.
For `throws`, success means normal return. For `returns_bool`, it means a
truthy result. The `async_` forms apply after `await`. `returns_checked`
describes the returned value.
In this version it gives no proof on TypeScript, TSX, JavaScript or Python, see
[limits.md](limits.md). Use a guard that throws, and write with the value that you checked.

| Key | Presence | Value |
| --- | --- | --- |
| `callee` | required | Imported or language callee. |
| `kind` | required | `throws`, `async_throws`, `returns_bool`, `async_returns_bool` or `returns_checked`. |
| `establishes` | required | Fact table. |
| `establishes.pred` | required | Predicate identifier. |
| `establishes.args` | required | Array of roles: `arg:N`, `arg:N.field` or `ret`. Only `returns_checked` takes `ret` and it requires it. |
| `arity` | optional | Parameter count. |
| `context` | optional | Context list. |

```toml
[[guard]]
callee.import = "./auth"
callee.name = "requireLogin"
kind = "async_throws"
establishes.pred = "Authenticated"
establishes.args = ["arg:0"]
arity = 1
context = []
```

## implies

An implication states which fact follows from a single premise.
Write each fact as a predicate with comma-separated variables in parentheses.
Use identifiers for variables. Only the second argument of `Allowed` takes
a constant, and it requires a single-quoted action name. Guard roles cannot
supply that constant. Implications cannot form cycles, even on one predicate.

A TSX, JavaScript or Python file uses only guards that name its language with
`lang`, `module` and `name`. If an implication needs a predicate that no such guard
establishes, no file of that language is analyzed. The report then has a shared
route failure for each file and is not complete, and the text output names the
first predicate that is missing. Add a guard with a language callee for it, but only
for a function that actually checks this predicate: veryn. trusts the policy, so a
guard that does not check it can make a wrong proof. If a guard for that language
already establishes the predicate but has no `module`, add the `module` to that guard
instead, under the same condition. Then run again: if another predicate is missing
too, the next run names that one.

| Key | Presence | Value |
| --- | --- | --- |
| `from` | required | Premise string using a defined predicate. |
| `to` | required | Conclusion string using a defined predicate and only variables from the premise. |
| `context` | optional | Context list. |

```toml
[[implies]]
from = "MemberOf(person, group)"
to = "Authenticated(person)"
context = []
```

## predicate

A predicate entry states which events invalidate a fact.
Without an entry, `alias_mutation` and `field_write` invalidate the fact.
`invalidated_by` replaces that default list. Omitting either default trigger
weakens the check. With `[]`, no trigger invalidates the fact.
The example keeps both defaults and adds `await`.
A fact that an implication derives is invalidated by the triggers of every
predicate on its way, from the predicate of the guard to the derived one. A
predicate without an entry counts with the default list, so to narrow the
list, write the entry for each of them.

The first guard to establish a custom predicate sets its argument count.
The built-in names take one argument (`Authenticated`, `InTx`), two
(`Equal`, `MemberOf`, `WithinRoot`) or three (`Allowed`). Acceptance of a
name does not imply that veryn models every use.

| Key | Presence | Value |
| --- | --- | --- |
| `name` | required | Built-in or guard-defined predicate identifier. |
| `invalidated_by` | required | Array of distinct triggers: `alias_mutation`, `await`, `field_write` or `field_write:field`. |
| `context` | optional | Context list. |

```toml
[[predicate]]
name = "Authenticated"
invalidated_by = ["alias_mutation", "field_write", "await"]
context = []
```

## loader

A loader states which table supplies the returned row and which argument
holds its key.
Declare every call that loads a row as a `[[loader]]`. A row from any other call, also
from a pure `[[non_guard]]`, can be an object that other code holds too, so a check
of it proves nothing. A SQL write by an id that was itself checked is not affected.

| Key | Presence | Value |
| --- | --- | --- |
| `callee` | required | Imported callee. |
| `returns_row` | required | Row description table. |
| `returns_row.table` | required | Nonempty table name. |
| `returns_row.key_arg` | required | Argument index. |
| `arity` | optional | Parameter count. |
| `context` | optional | Context list. |

```toml
[[loader]]
callee = { import = "./store", name = "load" }
returns_row.table = "workspaces"
returns_row.key_arg = 0
arity = 1
context = []
```

A `[[loader]]` entry says that the function returns a new object at every
call. veryn. does not check this. If the function can return the same object
twice, for example from a cache, a change of that object before the check can
be missed, and a read or write can be reported as established although the
check saw changed data. The proof does not list this as an assumption of its
own. It counts as part of `A1-guard-semantics-per-policy`. Declare a function
as a loader only if it reads the row anew each time.

## non_guard

A non-guard names a call that establishes no guard fact.
By default, `pure = false` means the call may change the guarded value.
See `MayMutation` in [analysis limits](limits.md).
Set `pure` to true only if the call does not mutate the guarded value.
Do not use it for a call that loads the row: declare that call as a [`[[loader]]`](#loader).

| Key | Presence | Value |
| --- | --- | --- |
| `callee` | required | Imported callee. |
| `pure` | optional | Boolean, default `false`. |
| `context` | optional | Context list. |

```toml
[[non_guard]]
callee = { import = "./log", name = "record" }
pure = false
context = []
```

## sink: explicit

An explicit sink names the action and the argument that supplies its resource.
Do not combine this form with SQL keys.

| Key | Presence | Value |
| --- | --- | --- |
| `callee` | required | Imported or language callee. |
| `action` | required | Action name. |
| `resource` | required | `arg:N` or `arg:N.field`. |
| `arity` | optional | Parameter count. |
| `context` | optional | Context list. |

```toml
[[sink]]
callee = { import = "./store", name = "save" }
action = "update"
resource = "arg:0"
arity = 1
context = []
```

## sink: SQL

A SQL sink identifies the statement and its parameters, then maps statement
kinds to actions for each table. Choose exactly one parameter form.
Replace `T` with a nonempty table name. Write it as your statements write it,
with the same letter case and the same schema: another spelling of the name is
reported as `UnsupportedSql`. If one table has exactly the name in the statement,
only that table counts, even when it has no action for that kind of statement.

| Key | Presence | Value |
| --- | --- | --- |
| `callee` | required | Imported callee. |
| `sql_arg` | required | Statement argument index. |
| `params_arg` | one of | Index of the argument containing the parameters. |
| `params_from_arg` | one of | First trailing parameter index. Must exceed `sql_arg`. Omit `arity`. |
| `dialect` | required | `generic`, `mysql`, `postgres` or `sqlite`. |
| `tables` | required | Nonempty table of per-table rules. |
| `tables.T.key` | required | Nonempty key column name. |
| `tables.T.action_for` | required | Nonempty map from `SELECT`, `INSERT`, `UPDATE` or `DELETE` to action names. |
| `tables.T.parent_key` | optional | Column identifier. Requires an `INSERT` action. |
| `tables.T.alternate_keys` | optional | Nonempty array of column identifiers, distinct from each other and the key ignoring ASCII case. |
| `tables.T.reference` | optional | Reference table declaration. Requires a `SELECT` action. |
| `tables.T.reference.kinds` | required | Exactly `["SELECT"]` inside the reference table. |
| `tables.T.reference.reason` | required | Nonblank explanation inside `reference`. |
| `tables.T.owner` | optional | Declares whose row it is. Cannot be combined with `reference`. |
| `tables.T.owner.column` | required | The `key` column of the table, inside `owner`. |
| `tables.T.owner.actions` | required | The action of `SELECT`, in an array, inside `owner`. No other statement kind may have that action. |
| `arity` | optional | Parameter count, only with `params_arg`. |
| `context` | optional | Context list. |

```toml
[[sink]]
callee.import = "./db"
callee.name = "db"
callee.method = "query"
sql_arg = 0
params_arg = 1
dialect = "postgres"
arity = 2
context = []
tables.labels.key = "id"
tables.labels.action_for = { SELECT = "read", INSERT = "create" }
tables.labels.parent_key = "group_id"
tables.labels.alternate_keys = ["code"]
tables.labels.reference.kinds = ["SELECT"]
tables.labels.reference.reason = "Labels supply display text."
tables.notes.key = "user_id"
tables.notes.action_for = { SELECT = "read", UPDATE = "update" }
tables.notes.owner.column = "user_id"
tables.notes.owner.actions = ["read"]
```

### Rows of the caller

A query that reads only the caller's own rows often has no guard. Two declarations
let veryn prove it: `principal_id`, as in the [entrypoint](#entrypoint) example, and
`owner`, as for the table `notes` in the example above.

`principal_id` says: when the function starts, this path holds the id of the
authenticated caller, as a text or number. `owner` says: a row whose column equals
that id belongs to that caller, who may read every column of it. Do not declare
`owner` for a table with a column that its owner must not read. veryn reads no foreign
keys, and a tool that proposes `owner` or `reference` lines from them does not make a
proof.
The foreign-key graph only says which predicate to look for; it never proves by itself.

The proof needs a `SELECT` of this one table, in the entry function itself, with
`user_id = $n` as a condition that every returned row meets. The value must be the one
that `principal_id` had when the function started. A join, a row lock, a function that
veryn does not know, a query in a helper or a value that may have changed keeps the
answer it has without the declarations. If the policy declares any `[[loader]]`,
there is no such proof. The proof lists the assumption `A9-declared-row-owner`.

Only a read with no call and no other query before it is proved. Read the id into a name
at the start, as in `const id = request.user.id`, and make the read directly after it. A
second query with the same name is Unknown with `MayMutation`, and so is a read after a
call such as `tick()`. If other code was given the request before, for example
`log(request)`, the result is Unknown too.

## Possible sinks

A policy names a method of an import, such as `db.query`. The same method on another
value, as in `const client = await db.connect(); client.query(...)`, may be the same
sensitive call. veryn does not follow that value. So that the report does not read as
complete, it lists each such call under `coverage.possible_sinks`, with its place and the
`[[sink]]` entries it may belong to. The file and the run then have
`enumeration_complete = false`, and `lower_bound` is `true`. Such a call has no
obligation: it is neither a finding nor a proof. Check it yourself, or write the call as
the policy names it.

A call is listed when its last name is that of the entry and its target is not known to be
something else. Known are:

- a function of the same file, if the name has one declaration and is not written
- a callee that the policy declares as a guard, a loader or a `[[non_guard]]`
- an import, or one method of it, unless it can be the sink (see below)
- a method of `Map`, `Set`, `WeakMap`, `WeakSet`, `URL`, `URLSearchParams`, `Headers` or
  `FormData`, called on a `const` that starts as a new one of these

A type annotation does not count, and neither does a class of the file or `new`. A call on
an import is listed if it is

- a longer path on the import of the entry, as in `db.pool.query(...)`
- another export of the module of the entry, as in `pool.query(...)`, or as in
  `import query from "../db"` and `query(...)`
- a path with two or more members on another import, as in `app.db.query(...)`
- the name and method of the entry from another path, such as `../db.js` or `@/db`
- on TypeScript, a call on a module of which the file writes a member, as in
  `app.query = db.query`
- a function of the entry under a local name, as in `import { removeFile as rm }`,
  `const { removeFile: rm } = require("./files")` or, on Python,
  `from files import remove_file as rm`

A file that exports such a function under a new name, as in
`export { removeFile as erase } from "./files"`, is listed at the line of the export. If
the entry names a method, as in `db.query`, this holds for its object `db`. On Python an
import under another name is such an export if the file itself does not call it, or if
another Python file imports the new name from a module with the name of the file, or
imports such a module and writes the new name.

If you know that such a call is something else, and a policy can name it, declare it as a
`[[non_guard]]` and leave `pure` at `false`.

On TSX, JavaScript and Python a call of a SQL sink on an unresolved value or on a changed
import has an Unknown obligation instead and is not listed a second time. An explicit sink
with an `import` has no obligations in these languages. There every call of it is listed,
the direct one too. To have it checked, name it with `lang` and `module`.

SARIF has the same list in the run properties, and SARIF and `veryn diff` add the reason
`possible_sinks`. The text output has one line each, for example
`possible sink not checked: src/a.ts:6:16 query (sink[0] ../db.db.query)`. The editor hook
reports `possible_sinks=<count>@<line>:<column>` when you edit the file that has the call,
and says nothing about such calls in other files. As for an
unmatched sink entry, a TypeScript project gets the project report also without
`--coverage`. The key is absent when nothing is listed.

## Policy entries that match no call

A `[[sink]]` entry that matches no call in the analyzed files makes the report
incomplete: `enumeration_complete` is `false` and `lower_bound` is `true`, even
when every file was read. Nothing was checked for that entry, so the report
must not read as a clean, complete run. A `[[guard]]` entry that matches no call
is listed as well, but it does not change `enumeration_complete`: a missing
guard cannot hide an obligation, it leaves the obligations of its sinks without
their check.

Both are listed under `coverage.unmatched_policy_entries` in JSON, under
`unmatched_policy_entries` in the SARIF run properties, and as one text line
each, for example
`policy entry matches no call: sink[0] app.store.remove (no_site)`.

`sink[0]` is the first `[[sink]]` table of the file and `guard[0]` the first
`[[guard]]` table; each kind is counted on its own, from zero. The callee is
written as `import.name`, `import.name.method`, or `lang:module.name` for a
language callee. A call that veryn. resolves counts only for the entry it was
matched to. If one module is named from two folder depths, each spelling is its
own entry, and one that no file uses is listed. The reason is `no_site`, or
`ambiguous` when only calls that veryn. could not resolve might belong to the
entry and each of them fits another entry as well: of such a call only the last
name is known, so neither entry counts as matched. A language callee can only
belong to calls in files of its language. The key is absent when every
entry matched.

Without `--coverage`, a project with only TypeScript files normally gets the
deep report, which has no place for this list. If a sink entry is unmatched,
`veryn analyze` writes the project report instead, in JSON and in SARIF, because
the deep report would look clean. A tool that reads the deep report must expect
this. When every sink entry matches, the output format does not change.

SARIF and `veryn diff` add the reason `unmatched_policy_entries` to the
incomplete run only for a sink entry. `veryn analyze` still exits with status 0
because it wrote a report; a side of `veryn diff` with such an entry is
incomplete, so `veryn diff` exits with status 3.

The editor hook speaks on every edit while a sink entry is unmatched, also for a
file that would be quiet otherwise. Its text says `coverage=partial` and
`unmatched_policy_sinks=<count>`. To make it quiet again, repair the entry or
remove it. A file for which the hook has no advisory keeps that answer.

If a file did not parse, veryn. does not see its calls, so an entry can be listed
although that file has the call. Repair the file first.

An imported guard counts as matched when any call in the analyzed files has its
last name, even if that call does not resolve to the guard's import.

A language callee of a sink counts as matched by any call with its name in that
language, even if `module` is wrong. Such a call is not hidden: it is counted in
`sink_sites` and `unanalyzed_sink_sites`, and its result is Unknown. So look at
the sink sites that were not analyzed as well as at this list.

## Errors

veryn reports one policy error at a time. Fix it and run `veryn analyze` again.
For `schema_version = 1`, the command prints this line on standard error:

```text
veryn: policy.toml: unsupported schema_version 1; this analyzer reads schema_version 0
```

With version 0 and a `[[guard]]` containing only `kind = "throws"`, it prints:

```text
veryn: policy.toml: guard[0]: missing key `callee`
```

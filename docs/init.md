# `veryn init`: a starter policy draft

```
veryn init <dir> [--print] [--force] [--from <coderabbit|greptile> <config>]
```

`veryn init` reads the source files in `<dir>` and writes a draft policy to
`<dir>/policy.draft.toml`. Every entry in the draft is a proposal, and every proposal is
UNCONFIRMED. A proposal comes from the name of a called function. It is a guess about
what your code might mean, not a result of analysis, and never proof of anything.

## What init does

- It captures the project the same way `veryn analyze` does.
- It reads TypeScript files (`.ts`, `.mts`, `.cts`, but not `.d.ts`) and looks at the
  calls in them.
- It writes `policy.draft.toml`. With `--print` it writes the draft to standard output
  instead and creates no file.
- Without `--print` it prints a short summary: the number of proposals and one line for
  each proposal.

## What init does not do

- It never creates, reads, edits or replaces `policy.toml`.
- `veryn analyze` never reads `policy.draft.toml`. A draft cannot change any result
  until a person turns it into `policy.toml`. Reports of the whole project, for example
  without a `policy.toml` or with `--coverage`, list the draft as non-source metadata and
  count it there.
- It never replaces an existing `policy.draft.toml` unless you pass `--force`, and even
  then it only replaces a regular file. It refuses a symbolic link or a directory.
- It proposes nothing for other languages in this version. Files in other languages are
  counted at the end of the draft under "Not scanned".
- It never proposes loaders, implications, predicates or non-guards. Those always come
  from a person.
- It never chooses the `kind` of a guard. Every guard says `kind = "EDIT"` with the facts
  init saw, see [The kind of a guard](#the-kind-of-a-guard), and analyze refuses a
  `policy.toml` in which an uncommented guard still says `kind = "EDIT"`.

## How a proposal is chosen

init only looks at a call when all of these hold:

- the call is not a construction (`new X()`),
- the callee is a statically resolved import with a runtime origin, such as
  `import { requireAdmin } from "./auth"` or `import * as auth from "./auth"`,
- the call does not pass spread arguments,
- the callee is the import itself or one member of it (`db.query`, but not
  `db.raw.query`).

Calls to local functions, calls through optional chaining (`auth.check?.()`), computed
calls (`obj[name]()`) and any other call give no proposal.

The matched name is the member name if there is one (`query` in `db.query`), otherwise
the imported name.

### Lexicons

- Guard words, in this order: `require`, `ensure`, `assert`, `check`, `authorize`,
  `authorise`, `verify`, `can`, `has`, `must`, `guard`, `permit`, `allow`.
- Sink words, in this order: `query`, `execute`, `exec`, `raw`, `run`, `insert`,
  `update`, `delete`, `destroy`, `remove`, `save`, `create`, `upsert`, `write`.

Guard words are checked first. A name that matches a guard word is a guard proposal and
never a sink proposal, so `canDelete` is a guard. The reported word is the first word in
the list that matches.

### Word-boundary rule

A name matches a lexicon word `w` when it equals `w`, or starts with `w` and the next
character is an ASCII uppercase letter, `_` or an ASCII digit. So `checkOut`,
`check_out`, `check2` and `check` match `check`; `checkout`, `checker` and `Check` do
not. The match is case-sensitive.

### Proposed predicate name

A guard proposal suggests a predicate name, which is only a placeholder to edit. It is
the rest of the name after the matched word, with leading `_` characters removed and the
first letter uppercased: `requireServiceWrite` gives `ServiceWrite` and `require_admin`
gives `Admin`. When nothing is left, or what is left starts with a digit, the whole name
with its first letter uppercased is used instead: `require` gives `Require`, `require_`
gives `Require_` and `assert2` gives `Assert2`.

### Entrypoints

An exported function is proposed as an entrypoint when it calls at least one proposed
sink. An exported function that only calls guards is not proposed. A default export is
skipped and counted at the end of the draft, because default-export entrypoints have no
agreed name yet.

### The kind of a guard

init never chooses the `kind` of a guard. Every guard proposal says `kind = "EDIT"`, and
`veryn analyze` refuses a `policy.toml` with that value
(``guard[0].kind: unknown value `EDIT` ``) and prints no verdict until a person picks `throws`, `async_throws`,
`returns_bool`, `async_returns_bool` or `returns_checked`. A wrong kind can make a call
count as a check although the guard has not refused yet, or has refused in a way the
handler ignores, so only a person who knows how the guard refuses can choose it.
In this version `returns_checked` gives no proof on TypeScript, TSX, JavaScript or Python,
see [limits.md](limits.md).

Below the `kind`, a comment lists the facts init saw, with no recommendation:

- `no definition found for N of M calls`: a guard from a package, a method such as
  `guard.check()`, a generator, a reassigned binding, or code init cannot read.
- For the definitions it found, in a TypeScript file of the project, also through a
  re-export: `async` or `not async`; `a throw in its own body` or
  `no throw in its own body`; `returns no value`,
  `returns only primitive values, such as a comparison, arithmetic, typeof or undefined`,
  or `returns another value, or init cannot read all of it`. Where the definitions differ, every fact that holds for one of
  them is listed.
- `its definition is async, so only async_throws or async_returns_bool can fit`: written
  only when init found a definition for every call and each one is async. It narrows the
  choice to two kinds and does not pick one.

A throw in its own body is a `throw` that leaves the function. One that a `catch` of the
same function takes does not count, nor one in an inner function such as a timer or a
`then` callback. Primitive values here are `true`, `false`, `undefined` and the results of a comparison, a
negation, arithmetic, `typeof` or `void`, also through a local variable. A field such as
`user.admin`, the result of a call, a parameter and any other constant, such as `1` or
`null`, count as another value. For an async function, the facts describe the values its
body returns, not the promise.

## Reading the draft

The only active line in the draft is `schema_version = 0`. Every proposal is commented
out, and each one says why it was proposed. A guard and a sink also say how many call
sites they have and where the first one is. A guard also lists the facts init saw in
its definition. Values marked `EDIT` are placeholders. Control characters, U+2028, U+2029
and bidirectional formatting characters in names and paths are written as escapes.

The end of the draft may list:

- `Not scanned`: files in other languages, counted by language.
- `Could not scan`: TypeScript files the frontend could not read, with the reason.
- `Default exports skipped`: how many default exports were left out.

## Turning a draft into a policy

1. Read each proposal and check it against your code. Delete the ones that are wrong.
2. Uncomment the ones you keep.
3. Replace every `EDIT` value. For a guard, set the real `kind` and the predicate and
   argument roles it establishes. For a sink, add either the SQL form (`sql_arg`,
   `params_arg`, `dialect` and `[sink.tables.<table>]`) or an explicit action and
   resource. In a SQL table, set `alternate_keys = ["slug"]` only after confirming
   that each column uniquely identifies a row and the guard accepts that identifier.
   The binder tries `key` first, then the listed columns in order. A guard on a
   different value does not cover the lookup. INSERT still uses only `parent_key`.
   For a table every user may read, such as a public catalogue, set
   `reference = { kinds = ["SELECT"], reason = "..." }` after review: its SELECTs
   then resolve under assumption A5 without a key or guard. Writes stay keyed.
   This applies only to a SELECT that reads just that table, with no join, no row lock,
   and no SQL function or type cast outside a short list of built-ins. A SELECT that
   reads `FROM` another policy table and joins the reference table is checked by the key
   and guard of the `FROM` table, and a proof of it then also rests on A5.
   For an entrypoint, set the parameter that holds the acting user.
4. Add the predicates, loaders and implications your project needs. init never proposes
   them.
5. Save the result as `policy.toml` and run `veryn analyze <dir>`.

Until step 5, nothing in the draft affects any verdict. A report of the whole project only
lists `policy.draft.toml` as non-source metadata and counts it.

## Migrating from CodeRabbit or Greptile (`--from`)

Pass `--from coderabbit <config>` (for `.coderabbit.yaml`) or `--from greptile <config>`
(for `greptile.json`) to append an offline, verdict-free migration report as a commented
block at the end of `policy.draft.toml`:

```sh
veryn init . --from coderabbit .coderabbit.yaml
veryn init . --from greptile greptile.json --print
```

- **Fail closed**: the config file is read and validated (UTF-8, at most 1,048,576 bytes)
  before capturing the project or touching `policy.draft.toml`. Any error exits 1 without
  creating or replacing the draft, even with `--force`.
- **Path filters**: CodeRabbit `reviews.path_filters` (`!glob` excludes, `glob` includes)
  and Greptile `ignorePatterns` (string split on LF or array of strings) are listed for
  reference only. veryn has no user path filter: it analyzes every source file it can
  capture and reports what it cannot analyze as `Unknown`.
- **Review instructions**: CodeRabbit `reviews.path_instructions` and Greptile
  `instructions` (reported for path `**`) are listed as comments. veryn checks policy
  predicates rather than prose; to enforce a rule, write it as a guard in `policy.toml`.
- **Not migrated**: every other key is listed by dotted name only (sorted ascending); its
  value is never printed.
- **Limits**: CodeRabbit configs are parsed with a strict hand-written YAML subset (any
  unsupported syntax fails closed with the line number). Greptile configs are parsed with
  `serde_json`, which keeps the last value when a JSON object contains duplicate keys.
  Nothing in the migration block changes any `veryn analyze`, `diff`, `comment` or
  `review` result.

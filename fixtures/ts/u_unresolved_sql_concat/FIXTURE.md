# U unresolved sql concat

Inert TypeScript input for static analysis only. Do not execute it. See spec §3.3 for TypeScript semantics and §3.1 for permission evaluation.

The policy takes the principal from parameter zero. It maps PostgreSQL updates of `workspaces` to update permission on the row selected by `id`.

Expect one obligation at `src/workspace.ts:4:9` with verdict `Unknown(UnresolvedSql)`. Expect neither a proof nor a missing-permission witness.

The SQL argument is a concatenation expression. Only direct SQL string literals can bind a row. The frontend treats this expression as opaque. Expect partial function coverage and a separate UnsupportedConstruct at `src/workspace.ts:4:18`. The only obligation cause is UnresolvedSql.

The initial v0 reference will record the canonical report for this case after independent checks of the outcome and coverage.

## Report version

IR version 1 adds separate normal and exceptional exits for calls and awaits.
The IR version is part of the analysis inputs, so the input digest and any
evidence IDs derived from it change. The expected findings stay the same.

IR version 2 lets calls and awaits in one region share an exceptional exit.
The new version changes the input digest and any evidence IDs derived from it.
The expected findings stay the same.

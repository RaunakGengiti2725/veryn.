# SELECT with narrowing clauses, wrong row

Inert TypeScript input for static analysis only. Do not execute it.

The guard `reader(u, r)` establishes `Allowed(u, 'read', r)`. The one exported function is one entrypoint with one SQL sink.

The statement is the same as in `sql_select_clauses_guarded`, but the guard covers `docId` while `$1` is bound to `otherId`. The narrowing clauses must not hide the wrong row.

The verdict of the sink is pinned in `crates/veryn-cli/tests/fixtures_sql.rs`; `expected.json` is the canonical report.

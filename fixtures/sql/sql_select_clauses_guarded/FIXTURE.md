# SELECT with narrowing clauses, guarded

Inert TypeScript input for static analysis only. Do not execute it.

The guard `reader(u, r)` establishes `Allowed(u, 'read', r)`. The one exported function is one entrypoint with one SQL sink.

The statement keys `documents` by `id = $1` and also has `NOT deleted`, `ORDER BY created_at` and `LIMIT 1`. Those clauses only narrow the rows read, so the key still binds `$1`, and the guard covers the argument bound to it.

The verdict of the sink is pinned in `crates/veryn-cli/tests/fixtures_sql.rs`; `expected.json` is the canonical report.

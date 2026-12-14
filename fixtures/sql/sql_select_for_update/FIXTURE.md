# SELECT with a row lock

Inert TypeScript input for static analysis only. Do not execute it.

The guard `admin(u, r)` establishes `Allowed(u, 'update', r)`. Each exported function is one entrypoint with one SQL sink.

A bare FOR UPDATE binds like the same SELECT. Other lock clauses stay unsupported.

The verdict of every sink is pinned in `crates/veryn-cli/tests/fixtures_sql.rs`; `expected.json` is the canonical report.

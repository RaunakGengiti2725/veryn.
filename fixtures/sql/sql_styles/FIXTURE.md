# Placeholder styles on the TypeScript route

Inert TypeScript input for static analysis only. Do not execute it.

The guard `admin(u, r)` establishes `Allowed(u, 'update', r)`. Each exported function is one entrypoint with one SQL sink.

`$n` (Postgres) and `?` (Sqlite) bind exactly. `:name`, `%s` and `%(name)s` stay Unknown on this route.

The verdict of every sink is pinned in `crates/veryn-cli/tests/fixtures_sql.rs`; `expected.json` is the canonical report.

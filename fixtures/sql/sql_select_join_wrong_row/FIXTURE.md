# SELECT with a join, wrong row

Inert TypeScript input for static analysis only. Do not execute it.

The guard `requirePublisher(u, r)` establishes `Allowed(u, 'read', r)` for `docId`. The one exported function is one entrypoint with one SQL sink.

The statement keys `documents` by `d.id = $1` under a join with `users`, but passes `otherId` for `$1`, a row the guard does not cover. The key still binds through the join, so the sink is a static candidate.

The verdict of the sink is pinned in `crates/veryn-cli/tests/fixtures_sql.rs`; `expected.json` is the canonical report.

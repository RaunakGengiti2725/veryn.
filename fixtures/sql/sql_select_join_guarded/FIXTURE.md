# SELECT with a join, guarded

Inert TypeScript input for static analysis only. Do not execute it.

The guard `requirePublisher(u, r)` establishes `Allowed(u, 'read', r)`. The one exported function is one entrypoint with one SQL sink.

The statement reads `documents d` joined to `users u` on `u.id = d.owner_id`, and keys `documents` by `d.id = $1`. Only a WHERE equality qualified by the primary table can bind the key; `users` is not a policy table, so its columns are only read. The guard covers the argument bound to `$1`, but not the row of `users`, and the policy does not say who may read that. So the sink is Unknown with `UnsupportedSql`, not a proof.

The verdict of the sink is pinned in `crates/veryn-cli/tests/fixtures_sql.rs`; `expected.json` is the canonical report.

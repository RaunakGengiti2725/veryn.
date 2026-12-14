# INSERT under the guarded parent

Inert TypeScript input for static analysis only. Do not execute it.

The guard `admin(u, r)` establishes `Allowed(u, 'update', r)`. Each exported function is one entrypoint with one SQL sink.

The INSERT is checked on the policy parent key `workspace_id`. Expect EstablishedUnderModel for both column orders.

The verdict of every sink is pinned in `crates/veryn-cli/tests/fixtures_sql.rs`; `expected.json` is the canonical report.

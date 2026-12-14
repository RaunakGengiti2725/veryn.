# INSERT shapes that cannot bind the parent key

Inert TypeScript input for static analysis only. Do not execute it.

The guard `admin(u, r)` establishes `Allowed(u, 'update', r)`. Each exported function is one entrypoint with one SQL sink.

Each INSERT lacks an exact marker for the parent key or has an unsupported shape. Expect Unknown, never EstablishedUnderModel.

The verdict of every sink is pinned in `crates/veryn-cli/tests/fixtures_sql.rs`; `expected.json` is the canonical report.

# INSERT without a policy parent key

Inert TypeScript input for static analysis only. Do not execute it.

The guard `admin(u, r)` establishes `Allowed(u, 'update', r)`. Each exported function is one entrypoint with one SQL sink.

The table maps INSERT but declares no parent key, so the INSERT stays unsupported. Expect Unknown.

The verdict of every sink is pinned in `crates/veryn-cli/tests/fixtures_sql.rs`; `expected.json` is the canonical report.

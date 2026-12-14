# Varargs parameters

Inert TypeScript input for static analysis only. Do not execute it.

The guard `admin(u, r)` establishes `Allowed(u, 'update', r)`. Each exported function is one entrypoint with one SQL sink.

`params_from_arg = 1`: marker `$k` is call argument `k`. Arity mismatches, spreads and unsupported key shapes stay Unknown.

The verdict of every sink is pinned in `crates/veryn-cli/tests/fixtures_sql.rs`; `expected.json` is the canonical report.

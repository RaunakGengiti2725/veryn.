# INSERT under another parent

Inert TypeScript input for static analysis only. Do not execute it.

The guard `admin(u, r)` establishes `Allowed(u, 'update', r)`. Each exported function is one entrypoint with one SQL sink.

The guarded id flows into a non-parent column and another value into the parent key. Expect StaticCandidate.

The verdict of every sink is pinned in `crates/veryn-cli/tests/fixtures_sql.rs`; `expected.json` is the canonical report.

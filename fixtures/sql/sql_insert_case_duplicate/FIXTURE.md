# INSERT with a case-variant duplicate of the parent-key column

Inert TypeScript input for static analysis only. Do not execute it.

The guard `admin(u, r)` establishes `Allowed(u, 'update', r)`. Each exported function is one entrypoint with one SQL sink.

SQLite matches column names case-insensitively, accepts a case-variant duplicate column and stores the first occurrence. In `insertCaseDupWrongFirst` the unguarded `otherId` is written by `WORKSPACE_ID` and the guarded `ws.id` only by the later `workspace_id`, so the row lands in another workspace. Any case-variant duplicate is unsupported, whichever value comes first. Expect Unknown for both sinks, never EstablishedUnderModel.

The verdict of every sink is pinned in `crates/veryn-cli/tests/fixtures_sql.rs`; `expected.json` is the canonical report.

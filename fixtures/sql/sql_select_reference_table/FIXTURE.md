# SELECT from a declared reference table

Inert TypeScript input for static analysis only. Do not execute it.

The policy declares `ref_items` a reference table for `SELECT`. The query
reads it by `slug`, which is not a key, and no guard runs. The expected
verdict is `EstablishedUnderModel` under the single assumption
`A5-declared-reference-table`.

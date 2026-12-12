# U unsupported construct

Inert TypeScript input for static analysis only. Do not execute it. See spec §3.3 for TypeScript semantics and §3.1 for permission evaluation.

The policy takes the principal from parameter zero. It maps PostgreSQL updates of `workspaces` to update permission on the row selected by `id`.

Expect one obligation at `src/workspace.ts:4:9` with verdict `Unknown(UnsupportedConstruct)`. Function coverage is partial. Expect neither a proof nor a missing-permission witness.

Generator suspension prevents complete control-flow analysis. Keep the indexed write after yield.

The initial v0 reference will record the canonical report for this case after independent checks of the outcome and coverage.

## Report version

IR version 1 adds separate normal and exceptional exits for calls and awaits.
The IR version is part of the analysis inputs, so the input digest and any
evidence IDs derived from it change. The expected findings stay the same.

IR version 2 lets calls and awaits in one region share an exceptional exit.
The new version changes the input digest and any evidence IDs derived from it.
The expected findings stay the same.

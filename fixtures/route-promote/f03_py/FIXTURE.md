# F03 Python twin

Inert input for static analysis only. Do not execute it.

Twin of `fixtures/ts/f03_alt_branch_join`. The source is a direct Python translation that imports from absolute modules. The policy is the TypeScript fixture's translated to Python names and absolute modules (`docflow.auth`, `docflow.db`), plus one Python shared-route guard per native guard. The native guards stay so the implications validate; the shared route binds only the Python guards.

The TypeScript original is `EstablishedUnderModel`. Expect one obligation at `src/workspace.py:11` that never proves. The shared route has no row loader yet, so the awaited `load_workspace` result is a dynamic value and the obligation is `Unknown(DynamicCall)`. The pin flips to `EstablishedUnderModel` when the shared route models loaders.

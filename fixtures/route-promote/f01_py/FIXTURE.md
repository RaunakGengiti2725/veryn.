# F01 Python twin

Inert input for static analysis only. Do not execute it.

Twin of `fixtures/ts/f01_login_vs_admin`. The source is a direct Python translation that imports from absolute modules. The policy is the TypeScript fixture's translated to Python names and absolute modules (`docflow.auth`, `docflow.db`), plus one Python shared-route guard per native guard. The native guards stay so the implications validate; the shared route binds only the Python guards.

Only `require_login` runs, which does not establish update permission. Expect the same obligation classes as the TypeScript original: one `StaticCandidate`, no `EstablishedUnderModel` and no shared failure.

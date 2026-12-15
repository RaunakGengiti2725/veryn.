# FWR Python twin

Inert input for static analysis only. Do not execute it.

Twin of `fixtures/ts/fwr_wrong_row`. The source is a direct Python translation that imports from absolute modules. The policy is the TypeScript fixture's translated to Python names and absolute modules (`docflow.auth`, `docflow.db`), plus one Python shared-route guard per native guard. The native guards stay so the implications validate; the shared route binds only the Python guards.

The update targets `body.target_id`, not the guarded row. Expect the same obligation classes as the TypeScript original: one `StaticCandidate`, no `EstablishedUnderModel` and no shared failure.

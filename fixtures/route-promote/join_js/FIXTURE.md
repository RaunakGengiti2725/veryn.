# join JavaScript twin

Inert input for static analysis only. Do not execute it.

Shared-route counterpart with bare package specifiers (`authlib`, `dblib`) and no auth or db source files: the modules are external packages. The policy has no loader. The two branches call different guards that both imply update permission. Expect exactly one `EstablishedUnderModel`, equal to `join_ts`, with both guards at the join.

## Input change

The handler gets the id of the workspace and no row, because a row that a caller passes
in is no longer proved after an awaited check.

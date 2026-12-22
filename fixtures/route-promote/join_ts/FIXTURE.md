# join TypeScript original

Inert input for static analysis only. Do not execute it.

TypeScript original for the `join_*` twins: the alternate-branch join of `fixtures/ts/f03_alt_branch_join` with bare package specifiers (`authlib`, `dblib`), no auth or db source files and no loader; the resource is the parameter `id`. Legacy route. Expect exactly one `EstablishedUnderModel`.

## Input change

The handler gets the id of the workspace and no row, because a row that a caller passes
in is no longer proved after an awaited check.

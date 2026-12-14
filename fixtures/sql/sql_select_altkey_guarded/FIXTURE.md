# SELECT by a declared alternate key

Inert TypeScript input for static analysis only. Do not execute it.

The policy declares `slug` unique. The guard checks `slug` and the query uses
`slug`. The expected verdict is `EstablishedUnderModel`.

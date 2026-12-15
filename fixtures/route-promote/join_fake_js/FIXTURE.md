# join_fake JavaScript twin

Inert input for static analysis only. Do not execute it.

Shared-route counterpart with bare package specifiers (`authlib`, `dblib`) and no auth or db source files: the modules are external packages. The policy has no loader. Identical to `join_js` except that both guards are imported from `fakelib`, which the policy does not name. Expect no `EstablishedUnderModel`: one `Unknown(OpaqueCall)` with taint at both guard calls.

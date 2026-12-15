# Native policy tsx

Inert input for static analysis only. Do not execute it.

Twin of `fixtures/ts/f03_alt_branch_join` with only the native policy form: the TypeScript policy with the entrypoint file renamed and no shared-route guards. The shared route cannot compile a native-only policy for this language, so every promoted file reports a `Compile` shared failure and nothing proves. Expect no obligation, no `EstablishedUnderModel` and exit status 0 as for any written report.

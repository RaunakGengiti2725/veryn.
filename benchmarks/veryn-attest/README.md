# veryn-attest cases

Signed records of a check, and what a verifier must say about each. The cases are
paired: `valid` is the control that must verify, and every other case is a record that
must be refused, each for one named reason.

Everything here is synthetic. The digests are repeated bytes. The signing keys are the
published test keys of RFC 8032 section 7.1 (TEST 1 signs, TEST 2 is the wrong key), so
they protect nothing.

## Layout

| path | content |
| --- | --- |
| `public.key` | The verifier's public key: 64 hex digits and a newline. |
| `presented.txt` | The digests the verifier holds, one per line: `tree`, `policy` or `report`, a space, and the digest as `b3:` plus 64 hex digits. |
| `cases/<name>.json` | The record: a DSSE envelope. |
| `cases/<name>.expect` | The expected outcome and a newline. |

## Reading a case

Call `veryn_attest::verify` with the bytes of `cases/<name>.json`, the key from
`public.key`, all three digests from `presented.txt` and no builder. The outcome is `Valid` when
it returns a statement, and otherwise the `Debug` form of the `Refusal`. It must equal
the content of `cases/<name>.expect` without the newline. A harness scores every case:
a refused `valid` is a failure, and so is any other case that is accepted or refused
for another reason.

| case | expected | what was done to the record |
| --- | --- | --- |
| `valid` | `Valid` | Nothing. |
| `tampered-payload` | `BadSignature` | The payload was replaced by a statement about another tree; the signature was kept. |
| `wrong-key` | `BadSignature` | Signed with a key other than `public.key`. |
| `wrong-tree` | `TreeMismatch` | Correctly signed, about another tree. |
| `wrong-policy` | `PolicyMismatch` | Correctly signed, under another policy. |
| `wrong-report` | `ReportMismatch` | Correctly signed, with another report. |
| `wrong-payload-type` | `WrongPayloadType` | The same statement, correctly signed as `application/json`. |
| `truncated-envelope` | `MalformedEnvelope` | The last 40 bytes are missing. |
| `duplicate-sig` | `MalformedEnvelope` | The signature object has `sig` twice. |
| `duplicate-signatures` | `MalformedEnvelope` | The envelope has `signatures` twice. |
| `extra-statement-member` | `Statement(NonCanonical)` | Correctly signed, but the statement has a member this crate does not write. |

`crates/veryn-attest/tests/benchmark.rs` runs every case and fails on a case without
an expectation, an expectation without a case, or a missing pair.

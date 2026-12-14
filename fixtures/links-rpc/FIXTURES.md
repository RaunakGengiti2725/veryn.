# RPC and topic link fixtures

Read each directory as a separate project. These files are inert parser
inputs. They omit generated modules and do not need a running service or
broker. A link identifies a possible destination, not proof of a policy
obligation.

## Expected records

Each `expected.toml` covers all three source files in its directory. The
RPC file defines the primary service and clients. The separate ambiguity
file adds a second service. The events file contains producers and consumers.
Records are static unless marked unknown.

| Case | Source records | Expected result |
| --- | --- | --- |
| R1 | `DocService/GetDoc` client and primary server | One `linked` link alone. With R5, two `ambiguous` links replace it. |
| R2 | `DocService/ListDocs` client and server | One `linked` link |
| R3 | `DocService/DeleteDoc` client | `unmatched`, even with R7 |
| R4 | `UserService/GetDoc` client | `unmatched` because the service differs |
| R5 | Second `DocService/GetDoc` server | The two candidates for R1 each get an `ambiguous` link |
| R6 | `DocService` client with a variable method | `unknown`, `DynamicMethod` |
| R7 | Unregistered `DocService/DeleteDoc` server | `unknown`, `UnresolvedRegistration` |
| R8 | Lookup on a local object | No RPC record |
| T1 | One `doc.created` producer and two consumers | Two `linked` links, one per consumer |
| T2 | `doc.archived` producer | `unmatched` |
| T3 | `doc.create` producer | `unmatched` because `doc.created` differs |
| T4 | Producer with a variable topic | `unknown`, `DynamicTopic` |
| T5 | Consumer with a pattern subscription | `unknown`, `PatternTopic` |
| T6 | Subscription on a cache | No topic record |

Unknown records never produce links or unmatched entries. `DynamicMethod`
keeps the service and sets `method = ""`. Both `DynamicTopic` and
`PatternTopic` set `topic = ""`. The `at` coordinate identifies the source
expression even when the field is empty.

## Language coverage

Every row includes R1 through R5, R8, T1 through T4 and T6 with the results
above. The remaining cases depend on the library. Counts cover the complete
directory and exclude links and unmatched entries. Each directory also has
five links and four unmatched entries.

| Directory | R6 | R7 | T5 | Servers | Clients | Producers | Consumers |
| --- | --- | --- | --- | ---: | ---: | ---: | ---: |
| `typescript` | DynamicMethod | N/A | PatternTopic | 3 | 5 | 4 | 3 |
| `tsx` | DynamicMethod | N/A | PatternTopic | 3 | 5 | 4 | 3 |
| `javascript` | DynamicMethod | N/A | PatternTopic | 3 | 5 | 4 | 3 |
| `python` | DynamicMethod | UnresolvedRegistration | PatternTopic | 4 | 5 | 4 | 3 |
| `go` | N/A | UnresolvedRegistration | N/A | 4 | 4 | 4 | 2 |
| `java` | N/A | UnresolvedRegistration | PatternTopic | 4 | 4 | 4 | 3 |
| `csharp` | N/A | UnresolvedRegistration | PatternTopic | 4 | 4 | 4 | 3 |
| `php` | DynamicMethod | UnresolvedRegistration | PatternTopic | 4 | 5 | 4 | 3 |
| `ruby` | DynamicMethod | UnresolvedRegistration | PatternTopic | 4 | 5 | 4 | 3 |

- R6: Go, Java and C# have no direct dynamic method selection on these typed stubs.
- R7: In grpc-js, a handler object gets its service identity only at `addService`.
  A standalone object cannot identify an unregistered service.
- T5: Sarama's `ConsumePartition` takes one exact topic, not a pattern.

## Matching limits

RPC keys use the service and PascalCase method name, not the proto package.
The examples avoid acronyms and digits in method names. C# client calls
drop the `Async` suffix. Ruby method names convert from snake case.
Topic matching is case-sensitive and does not expand wildcards.

Coordinates use one-based lines and byte columns. For example, the first
byte after a Go tab is column 2. A PHP producer points to `produce`, not
`newTopic`. A Java listener points to `@KafkaListener`. The TSX files
use the same source as TypeScript but have their own `.tsx` coordinates.

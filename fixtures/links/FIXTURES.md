# HTTP link fixtures

Read each language directory as a separate project. The source files are
parser inputs, not programs to run. Each `expected.toml` records four routes,
seven clients, four links and two unmatched clients. A link describes a
possible HTTP destination. It does not prove a policy obligation.

## Cases by language

The first eight cases follow the order of the calls in each client function.
Case 9 is the route inside the mounted group. The columns name the source
files; each cell gives the expected result.

| Case | Go `links.go` | Java `Links.java` | C# `Links.cs` | PHP `links.php` | Ruby `links.rb` |
| --- | --- | --- | --- | --- | --- |
| 1. GET `/docs/42?view=full` | linked | linked | linked | linked | linked |
| 2. POST `/docs` | linked | linked | linked | linked | linked |
| 3. POST `/docs/42` | unmatched | unmatched | unmatched | unmatched | unmatched |
| 4. GET `/Docs/42` | unmatched | unmatched | unmatched | unmatched | unmatched |
| 5. GET `/docs/new` | ambiguous (2) | ambiguous (2) | ambiguous (2) | ambiguous (2) | ambiguous (2) |
| 6. GET with a variable URL | unknown: DynamicPath | unknown: DynamicPath | unknown: DynamicPath | unknown: DynamicPath | unknown: DynamicPath |
| 7. Variable method on `/docs` | unknown: DynamicMethod | unknown: DynamicMethod | unknown: DynamicMethod | unknown: DynamicMethod | unknown: DynamicMethod |
| 8. Cache or header lookup | no record | no record | no record | no record | no record |
| 9. GET `/list` under `/api` | unknown: UnresolvedMount | unknown: UnresolvedMount | unknown: UnresolvedMount | unknown: UnresolvedMount | unknown: UnresolvedMount |

## Reading the records

The client path omits the host and query. The link path names the matching
route template. In case 5, `/docs/{}` and `/docs/new` both match. The two
links preserve both candidates without applying framework precedence.
Case 4 differs from case 1 only in the normalized path's capitalization.

An unknown client keeps the literal field and leaves the dynamic field
empty. Unknown clients do not appear in `unmatched`. Case 9 keeps the local
path `/list` because the matcher does not compose prefixes. The mount is a
Go subrouter, a Spring class mapping, a C# route group, a Laravel prefix
or a Rails scope.

Coordinates start at the call receiver or the opening `@` or `[` of an
annotation or attribute. Lines and byte columns start at one. A Go tab
counts as one byte. Java and C# controller methods supply handler names.
PHP closures, Sinatra blocks and Rails target strings leave `handler` empty.

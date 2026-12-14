# Match HTTP calls to route registrations

Run `veryn links <dir>` to find client calls and route registrations in local
source files. The command reads code without running it or sending requests.
It prints one JSON document. It does not change `veryn analyze` or supply
evidence for a policy verdict.

From the repository root, try:

```sh
veryn links fixtures/links/typescript
```

In this example, `fetch("/docs/new")` matches both `/docs/:id` and
`/docs/new`. The report lists both candidates as `ambiguous`. It does not
choose one based on registration order or framework precedence.

## Read the report

The schema is `veryn.links/0`. Paths in source coordinates are relative to
the input directory. Lines and **byte** columns start at 1. A route points
to its registration call or the `@` of its decorator. A client points to
the start of its call.

- `route` lists one registration per method. `handler` is empty unless the
  handler has a plain identifier. Express `all` gives `ANY`.
- `client` lists recognized calls. Both arrays sort by `at`: file path first,
  then numeric line and byte column. A `static` record has an empty `cause`.
- `link` pairs a static client with each matching static route, sorted by
  `client` and then `route`. It gives the client's method and the route's
  normalized path. `linked` means exactly one candidate matched.
- `unmatched` lists static clients with no matching static route, in client
  order. Both `link` and `unmatched` use the same coordinate order. A missing
  candidate does not mean a service or route is absent.
- `coverage.scanned` and `coverage.not_scanned` count files by language.
  Check the latter for unsupported languages, declarations, unreadable files
  and parse failures. Non-source files and excluded directories do not count.

An `unknown` observation never participates in matching. `DynamicPath` means
the extractor could not determine a path, for example after concatenation or
interpolation inside a segment. `DynamicMethod` means the method could not
be determined. The undetermined field is empty. `UnresolvedMount` retains
the local path of a router or blueprint without guessing its prefix.

## What matches

The method must agree unless the route accepts `ANY`. The paths must have
the same number of segments. Case and trailing slashes matter. The command
strips client query strings and HTTP or HTTPS origins, including ports.
The remaining path must start with `/`. A relative path like `docs/new` or
an interpolated URL prefix like `${base}/docs/new` gives `DynamicPath`.
**Hosts are not compared.** Two unrelated services can therefore match.
Even a unique match does not establish that a request reaches a handler.

Route parameters such as `:id`, `{id}`, `<id>` and `<int:id>` become `{}`.
Each matches a single client segment. In a JavaScript template literal or
Python f-string, a whole-segment substitution also becomes `{}`. This client
placeholder matches only a route placeholder, never a literal like `new`.

## Recognized source forms

The extractor checks local bindings in each file, then matches across files
and languages. It does not follow re-exports or infer framework wrappers.

| Source | Registrations | Client calls |
| --- | --- | --- |
| TypeScript, TSX, JavaScript | Express apps created from a default import or `require("express")`; `Router()` and `express.Router()` have unresolved mounts. | Unshadowed `fetch` with GET by default or a method in an options object; methods on a default Axios import. |
| Python | FastAPI and Flask app decorators, including `api_route` and `route` with literal method lists. `APIRouter` and `Blueprint` have unresolved mounts. | Methods on imported `requests` and `httpx` modules, plus `requests.request(method, url)`. |

The named verb methods are `get`, `post`, `put`, `patch` and `delete`.
Other call shapes may produce no observation. A scanned file is not a
guarantee that every HTTP interaction was recognized.

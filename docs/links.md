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
For `//host/path`, it also strips the host; an empty or interpolated host gives `DynamicPath`.
The remaining path must start with `/`. A relative path like `docs/new` or
an interpolated URL prefix like `${base}/docs/new` gives `DynamicPath`.
**Hosts are not compared.** Two unrelated services can therefore match.
Even a unique match does not establish that a request reaches a handler.

Route parameters such as `:id`, `{id}`, `<id>` and `<int:id>` become `{}`.
Each matches a single non-empty client segment. In a JavaScript template literal or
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

## Wave 1 shapes

Run `veryn links fixtures/links/go` to see how a Go mux and its clients
match. The scanner checks imports and receiver bindings in the same file.
For example, a cache's `Get` method does not count as `net/http.Get`.

- **Go:** With `net/http`, `Handle` and `HandleFunc` work on the package,
  `DefaultServeMux` and `NewServeMux()` bindings. A pattern without a method
  accepts `ANY`. Both `{id}` and `{rest...}` stand for one segment in this
  model. Clients include `Get`, `Head`, `Post`, `PostForm`, `NewRequest` and
  `NewRequestWithContext`, with literal methods or `http.MethodGet`-style constants.
- **Java:** Spring `@RestController` and `@Controller` methods can use the
  five verb mappings or `@RequestMapping` with `value` or `path` and an
  optional `RequestMethod`. Clients include `RestTemplate` GET and POST
  helpers, `put`, `delete`, `exchange` and `WebClient` verb or `method`
  calls followed by `uri`.
- **C#:** ASP.NET Core `WebApplication` parameters and builder results
  support `MapGet` and its other verb forms, plus `MapMethods`. MVC
  controllers support `[HttpGet]` and related attributes. `{id:int}` is
  a placeholder. `HttpClient` supports asynchronous verb calls, GET helpers
  and `SendAsync` with a new `HttpRequestMessage`.
- **PHP:** Laravel's `Route` facade supports the five verbs, `any` and
  `match`. Guzzle `Client` instances support `request` and the five verbs.
- **Ruby:** Sinatra routes use a block at the top level or in a
  `Sinatra::Base` subclass. Rails routes use `to:` inside a routes `draw`
  block. Clients include `Net::HTTP.get` and `get_response` with `URI(...)`,
  Faraday verb calls and `Faraday.new(...).run_request`.

The scanner reports `UnresolvedMount` for routes on nested Go muxes, under
Spring class mappings, in ASP.NET groups or controller prefixes, in Laravel
route groups and in Ruby scopes, namespaces or mounts. The mount itself is
not a route. The scanner reports declared paths without applying configuration
prefixes such as a Laravel route service provider's `/api` for `routes/api.php`,
a Spring servlet context path, ASP.NET `UsePathBase` or a Go mux mount in
another file. Other source languages count toward `coverage.not_scanned`.

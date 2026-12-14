use std::{fmt::Write, fs, path::Path};
use veryn_core::id::RepoPath;
use veryn_lang::links::{Report, scan};

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/links");
const LANGS: [&str; 5] = ["go", "java", "csharp", "php", "ruby"];

fn assert_mounted(report: &Report, routes: usize, clients: usize) {
    assert_eq!(report.route.len(), routes, "{report:?}");
    assert_eq!(report.client.len(), clients);
    for route in &report.route {
        assert_eq!(
            (route.status, route.cause),
            ("unknown", "UnresolvedMount"),
            "{route:?}"
        );
    }
    assert!(report.link.is_empty());
}

#[test]
fn links_wave1_go_mux_through_variable_is_mounted() {
    let r = source(
        "main.go",
        r#"package main
import "net/http"
func logging(h http.Handler) http.Handler { return h }
func newAPI() *http.ServeMux {
    m := http.NewServeMux()
    m.HandleFunc("GET /users", users)
    return m
}
func main() {
    api := http.NewServeMux()
    api.HandleFunc("GET /docs/{id}", show)
    w := logging(api)
    http.Handle("/api/", http.StripPrefix("/api", w))
    inner := http.NewServeMux()
    inner.HandleFunc("GET /items", items)
    var h http.Handler = inner
    http.Handle("/v2/", h)
    third := http.NewServeMux()
    third.HandleFunc("GET /things", things)
    alias := third
    http.Handle("/v3/", http.StripPrefix("/v3", alias))
    http.Handle("/v4/", http.StripPrefix("/v4", newAPI()))
    http.Get("/docs/7")
    http.Get("/items")
    http.Get("/things")
    http.Get("/users")
}"#,
    );
    assert_eq!(r.unmatched.len(), 4, "{r:?}");
    assert!(r.link.is_empty());
    for path in ["/docs/{}", "/items", "/things", "/users"] {
        let route = r.route.iter().find(|route| route.path == path).unwrap();
        assert_eq!((route.status, route.cause), ("unknown", "UnresolvedMount"));
    }
    for serve in [
        r#"http.ListenAndServe(":8080", logging(mux))"#,
        r#"http.ListenAndServeTLS(":8080", cert, key, logging(mux))"#,
        r#"srv := &http.Server{Handler: logging(mux)}"#,
    ] {
        let root = source(
            "root.go",
            &format!(
                r#"package main
import "net/http"
func main() {{
    mux := http.NewServeMux()
    mux.HandleFunc("GET /ok", ok)
    {serve}
    http.Get("/ok")
}}"#
            ),
        );
        assert_eq!(root.route[0].status, "static", "{serve}");
        assert_eq!(root.link.len(), 1, "{serve}");
        assert_eq!(root.link[0].status, "linked");
    }
    let nested = source(
        "nested.go",
        r#"package main
import "net/http"
func main() {
    m := http.NewServeMux()
    m.HandleFunc("GET /nested", h)
    http.ListenAndServe(":8080", logging(http.StripPrefix("/api", m)))
    other := http.NewServeMux()
    other.HandleFunc("GET /stored", h)
    config := Config{Handler: other}
    http.Get("/nested")
    http.Get("/stored")
}"#,
    );
    assert_mounted(&nested, 2, 2);
}

#[test]
fn links_wave1_php_group_on_variable_is_mounted() {
    let r = source(
        "routes.php",
        r#"<?php
use Illuminate\Support\Facades\Route;
use GuzzleHttp\Client;
$r = Route::prefix('v2');
$r->group(function () {
    Route::get('/things', 'ThingController@index');
});
Route::group(['prefix' => 'api'], function () {
    Route::get('/users/{id}', 'UserController@show');
});
$g = Route::middleware('auth');
$g->prefix('v3')->group(function () {
    Route::get('/items', 'ItemController@index');
});
$c = new Client();
$c->get('/things');
$c->get('/users/7');
$c->get('/items');"#,
    );
    assert_mounted(&r, 3, 3);
    assert_eq!(r.unmatched.len(), 3);
}

#[test]
fn links_wave1_chained_group_is_mounted() {
    let r = source(
        "routes.php",
        r#"<?php
use Illuminate\Support\Facades\Route;
use GuzzleHttp\Client;
Route::prefix('api')->middleware('auth')->group(function () {
    Route::get('/docs/{id}', [DocController::class, 'show']);
});
Route::middleware('auth')->prefix('v2')->group(function () {
    Route::get('/items', [ItemController::class, 'index']);
});
Route::middleware('auth')->group(function () {
    Route::get('/plain', [PlainController::class, 'index']);
});
function calls() {
    $c = new Client();
    $c->get('/items');
    $c->get('/docs/7');
    $c->get('/plain');
}"#,
    );
    assert_mounted(&r, 3, 3);
    assert_eq!(r.unmatched.len(), 3);
}

#[test]
fn links_wave1_unrecognized_interpolation_is_dynamic() {
    let r = source(
        "routes.php",
        r#"<?php
use Illuminate\Support\Facades\Route;
use GuzzleHttp\Client;
Route::get('/docs/{id}', [DocController::class, 'show']);
function calls($x) {
    $c = new Client();
    $c->get("/docs/{$x->id()}");
}"#,
    );
    assert_eq!(r.route[0].status, "static");
    assert_eq!(r.client.len(), 1);
    let c = &r.client[0];
    assert_eq!((c.status, c.cause), ("unknown", "DynamicPath"));
    assert!(c.path.is_empty() && r.link.is_empty() && r.unmatched.is_empty());
}

#[test]
fn links_wave1_wrapped_mux_is_mounted() {
    let r = source(
        "main.go",
        r#"package main
import "net/http"
func logging(h http.Handler) http.Handler { return h }
func main() {
    api := http.NewServeMux()
    api.HandleFunc("GET /docs/{id}", show)
    outer := http.NewServeMux()
    outer.Handle("/api/", http.StripPrefix("/api", logging(api)))
    v2 := http.NewServeMux()
    v2.HandleFunc("GET /items", items)
    outer.Handle("/v2/", logging(v2))
    http.Get("/docs/7")
    http.Get("/items")
}"#,
    );
    assert!(
        !r.route
            .iter()
            .any(|route| route.path == "/v2/" || route.path == "/api/")
    );
    assert_mounted(&r, 2, 2);
    assert_eq!(r.unmatched.len(), 2);
}

#[test]
fn links_wave1_qualified_and_inherited_mapping_is_mounted() {
    let r = source(
        "DocController.java",
        r#"import org.springframework.web.bind.annotation.RestController;
import org.springframework.web.bind.annotation.GetMapping;
import org.springframework.web.client.RestTemplate;
@RestController
@org.springframework.web.bind.annotation.RequestMapping("/api")
class DocController {
    @GetMapping("/docs/{id}") String show() { return ""; }
}
class Caller {
    void run() {
        RestTemplate rt = new RestTemplate();
        rt.getForObject("/docs/7", String.class);
    }
}"#,
    );
    assert_mounted(&r, 1, 1);
    let inherited = source(
        "Api.java",
        r#"import org.springframework.web.bind.annotation.RestController;
import org.springframework.web.bind.annotation.RequestMapping;
import org.springframework.web.bind.annotation.GetMapping;
import org.springframework.web.client.RestTemplate;
@RequestMapping("/api")
abstract class BaseApi {}
@RestController
class DocController extends BaseApi {
    @GetMapping("/docs/{id}") String show() { return ""; }
}
@RequestMapping("/v2")
interface Api {}
@RestController
class ItemsController implements Api {
    @GetMapping("/items") String list() { return ""; }
}
class Caller {
    void run() {
        RestTemplate rt = new RestTemplate();
        rt.getForObject("/docs/7", String.class);
        rt.getForObject("/items", String.class);
    }
}"#,
    );
    assert_mounted(&inherited, 2, 2);
}

#[test]
fn links_wave1_qualified_and_inherited_route_is_mounted() {
    let r = source(
        "Program.cs",
        r#"using Microsoft.AspNetCore.Builder;
using Microsoft.AspNetCore.Mvc;
using System.Net.Http;
var app = WebApplication.CreateBuilder(args).Build();
var g = app.MapGroup("/api");
g.MapGet("/docs/{id}", Show);
app.MapGroup("/v2").RequireAuthorization().MapGet("/items", Items);
var client = new HttpClient();
await client.GetAsync("/docs/7");
await client.GetAsync("/items");
await client.GetAsync("/plain/7");
[ApiController]
[Microsoft.AspNetCore.Mvc.Route("api")]
public class PlainController : ControllerBase {
    [HttpGet("plain/{id}")]
    public string Get(int id) => "";
}"#,
    );
    assert_mounted(&r, 2, 3);
    let inherited = source(
        "Api.cs",
        r#"using Microsoft.AspNetCore.Mvc;
using System.Net.Http;
[Route("api")]
public abstract class BaseApi : ControllerBase {}
[ApiController]
public class ItemsController : BaseApi {
    [HttpGet("/items/{id}")]
    public string Get(int id) => "";
}
[ApiController]
[RouteAttribute("v3")]
public class ThingsController : ControllerBase {
    [HttpGet("/things/{id}")]
    public string Get(int id) => "";
}
[Microsoft.AspNetCore.Mvc.ApiControllerAttribute]
[Route("v4")]
public class Other {
    [Microsoft.AspNetCore.Mvc.HttpGetAttribute("/other")]
    public string Get() => "";
}
public class Caller {
    public async void Run() {
        var client = new HttpClient();
        await client.GetAsync("/items/7");
        await client.GetAsync("/things/7");
        await client.GetAsync("/other");
    }
}"#,
    );
    assert_mounted(&inherited, 3, 3);
}

fn files(lang: &str) -> Vec<(RepoPath, Vec<u8>)> {
    let mut files: Vec<_> = fs::read_dir(Path::new(ROOT).join(lang))
        .unwrap()
        .map(Result::unwrap)
        .filter(|f| f.file_name() != "expected.toml")
        .map(|f| {
            (
                RepoPath::new(f.file_name().to_str().unwrap()).unwrap(),
                fs::read(f.path()).unwrap(),
            )
        })
        .collect();
    files.sort();
    files
}

fn run(files: &[(RepoPath, Vec<u8>)]) -> Report {
    scan(
        &files
            .iter()
            .map(|(p, b)| (p, b.as_slice()))
            .collect::<Vec<_>>(),
    )
}

fn source(path: &str, text: &str) -> Report {
    scan(&[(&RepoPath::new(path).unwrap(), text.as_bytes())])
}

// Render the fixed string-only fixture format, without a TOML dependency.
fn fixture(report: &Report) -> String {
    let mut out = String::from("schema = \"veryn.links-fixture/0\"\n");
    macro_rules! rows {
        ($array:ident: $($key:ident),+) => {
            for row in &report.$array {
                writeln!(out, "\n[[{}]]", stringify!($array)).unwrap();
                $(writeln!(out, "{} = {:?}", stringify!($key), row.$key).unwrap();)+
            }
        };
    }
    rows!(route: method, path, at, handler, status, cause);
    rows!(client: method, path, at, status, cause);
    rows!(link: client, route, method, path, status);
    rows!(unmatched: client);
    out
}

#[test]
fn links_wave1_fixtures_match_expected() {
    for lang in LANGS {
        let report = run(&files(lang));
        assert_eq!(report.coverage.scanned[lang], 1);
        assert_eq!(
            fixture(&report),
            fs::read_to_string(Path::new(ROOT).join(lang).join("expected.toml")).unwrap(),
            "{lang}"
        );
    }
}

#[test]
fn links_wave1_lookalikes_yield_nothing() {
    for lang in LANGS {
        let r = run(&files(lang));
        assert_eq!(r.client.len(), 7, "{lang}");
    }
    for (file, code) in [
        (
            "x.go",
            "package p\nfunc f(){ get(\"/x\"); http.Get(\"/x\") }",
        ),
        (
            "x.java",
            "@interface GetMapping {} @RestController class D { @GetMapping(\"/x\") void f() {} }",
        ),
        (
            "x.cs",
            "using Microsoft.AspNetCore.Builder; class D { void F(Cache c){ c.MapGet(\"/x\", h); } }",
        ),
        ("x.php", "<?php class Route {} Route::get('/x', $h);"),
        (
            "x.rb",
            "require 'sinatra'\nclass D\n def get(p); end\n get '/x' do; end\nend",
        ),
    ] {
        let r = source(file, code);
        assert_eq!(r.coverage.scanned.len(), 1, "{file}");
        assert!(r.route.is_empty() && r.client.is_empty(), "{file}: {r:?}");
    }
}

#[test]
fn links_wave1_dynamic_is_unknown_never_linked() {
    for (file, code) in [
        (
            "x.cs",
            r#"using System.Net.Http; var c=new HttpClient(); c.GetAsync($"/docs/x{id}"); c.GetAsync($"/docs/{id}");"#,
        ),
        (
            "x.php",
            r#"<?php use GuzzleHttp\Client; $c=new Client(); $c->get("/docs/x$id"); $c->get("/docs/{$id}");"#,
        ),
        (
            "x.rb",
            "require 'faraday'\nFaraday.get(\"/docs/x#{id}\")\nFaraday.get(\"/docs/#{id}\")",
        ),
    ] {
        let r = source(file, code);
        assert_eq!(r.client.len(), 2, "{file}: {r:?}");
        assert_eq!(r.client[0].cause, "DynamicPath", "{file}: {r:?}");
        assert_eq!(r.client[1].path, "/docs/{}", "{file}");
        assert_eq!(r.unmatched.len(), 1);
    }
    for lang in LANGS {
        let r = run(&files(lang));
        for (client, cause) in [
            (&r.client[5], "DynamicPath"),
            (&r.client[6], "DynamicMethod"),
        ] {
            assert_eq!((client.status, client.cause), ("unknown", cause), "{lang}");
            assert!(!r.link.iter().any(|l| l.client == client.at));
            assert!(!r.unmatched.iter().any(|l| l.client == client.at));
        }
        let mounted = r.route.iter().find(|v| v.path == "/list").unwrap();
        assert_eq!(
            (mounted.status, mounted.cause),
            ("unknown", "UnresolvedMount"),
            "{lang}"
        );
        assert!(!r.link.iter().any(|l| l.route == mounted.at));
    }
}

#[test]
fn links_wave1_ambiguous_lists_every_candidate() {
    for lang in LANGS {
        let r = run(&files(lang));
        let paths: Vec<_> = r
            .link
            .iter()
            .filter(|l| l.client == r.client[4].at && l.status == "ambiguous")
            .map(|l| l.path.as_str())
            .collect();
        assert_eq!(paths, ["/docs/{}", "/docs/new"], "{lang}");
    }
}

#[test]
fn links_wave1_mount_registration_has_no_route() {
    for lang in LANGS {
        let r = run(&files(lang));
        assert_eq!(r.route.len(), 4, "{lang}");
        assert!(!r.route.iter().any(|v| v.path.starts_with("/api")));
    }
}

#[test]
fn links_wave1_go_pattern_without_method_is_any() {
    let r = source(
        "x.go",
        "package p\nimport \"net/http\"\nfunc f(){ http.HandleFunc(\"/docs/{id}\", h); http.Get(\"/docs/1\") }",
    );
    assert_eq!(r.route[0].method, "ANY");
    assert_eq!(r.link[0].status, "linked");
}

#[test]
fn links_wave1_output_is_deterministic() {
    let mut all: Vec<_> = LANGS.into_iter().flat_map(files).collect();
    let first = run(&all);
    assert_eq!(first, run(&all));
    all.reverse();
    assert_eq!(first, run(&all));
}

#[test]
fn links_wave1_protocol_relative_url_strips_host() {
    let ts = source(
        "x.ts",
        r#"import express from "express"; const app=express(); app.get("/docs/new",h); fetch("//svc.invalid/docs/new"); fetch(`//${host}/docs`); fetch("///docs");"#,
    );
    assert_eq!(ts.client.len(), 3);
    for c in &ts.client[1..] {
        assert_eq!((c.status, c.cause), ("unknown", "DynamicPath"));
    }
    let go = source(
        "x.go",
        "package p\nimport \"net/http\"\nfunc f(){ http.HandleFunc(\"GET /docs/new\", h); http.Get(\"//svc.invalid/docs/new\") }",
    );
    for r in [ts, go] {
        assert_eq!(r.link.len(), 1);
        assert_eq!(r.link[0].status, "linked");
        assert_eq!(r.client[0].path, "/docs/new");
        assert!(r.unmatched.is_empty());
    }
}

#[test]
fn links_wave1_empty_segment_never_matches_placeholder() {
    let r = source(
        "x.ts",
        r#"import express from "express"; const app=express(); app.get("/docs/:id",h); app.get("/:a/:b/:c",h); fetch("/docs/"); fetch("//svc.invalid/cls2");"#,
    );
    assert_eq!(r.route.len(), 2);
    assert!(r.link.is_empty());
    assert_eq!(r.unmatched.len(), 2);
    assert_eq!(r.unmatched[0].client, r.client[0].at);
}

#[test]
fn links_wave1_alternate_bindings_and_methods() {
    for (file, code) in [
        (
            "x.go",
            r#"package p
import ("net/http")
func f(){ m:=http.NewServeMux(); m.Handle("PATCH /docs/{rest...}",h); http.NewRequestWithContext(ctx,http.MethodPatch,`/docs/42`,nil) }
func other(http Cache){ http.Get("/wrong") }"#,
        ),
        (
            "x.java",
            r#"import org.springframework.web.bind.annotation.*;
import org.springframework.web.reactive.function.client.WebClient;
import org.springframework.http.HttpMethod;
@RestController class D {
 @PatchMapping(path="/docs/{id}") void edit(){}
 void f(){ var w=WebClient.builder().build(); w.method(HttpMethod.PATCH).uri("/docs/42"); }
 void other(Cache w){ w.get().uri("/wrong"); }
}"#,
        ),
        (
            "x.cs",
            r#"using Microsoft.AspNetCore.Builder;
using System.Net.Http;
var b=WebApplication.CreateBuilder(args);
var app=b.Build();
app.MapMethods("/docs/{id:int}",new[] {"PATCH","POST"},Edit);
var c=new HttpClient();
c.SendAsync(new HttpRequestMessage(HttpMethod.Patch,@"/docs/42"));"#,
        ),
        (
            "x.php",
            r#"<?php
use Illuminate\Support\Facades\Route;
use GuzzleHttp\Client;
Route::match(['PATCH','POST'],'/docs/{id}',[X::class,'edit']);
$c=new Client(); $c->patch('/docs/42');"#,
        ),
        (
            "x.rb",
            "require 'sinatra'\nrequire 'faraday'\npatch '/docs/:id' do; end\nFaraday.new.run_request(:patch,'/docs/42',nil,{})",
        ),
    ] {
        let r = source(file, code);
        assert_eq!(r.client.len(), 1, "{file}: {r:?}");
        assert_eq!(r.link.len(), 1, "{file}: {r:?}");
        assert_eq!(r.link[0].method, "PATCH");
        assert_eq!(r.link[0].path, "/docs/{}");
        if matches!(file, "x.cs" | "x.php") {
            assert_eq!(r.route.len(), 2);
            assert_eq!(r.route[1].method, "POST");
            assert_eq!(r.route[1].handler.to_lowercase(), "edit");
        }
    }
}

use std::{fmt::Write, fs, path::Path};
use veryn_core::id::RepoPath;
use veryn_lang::links::{Report, scan};

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/links");
const LANGS: [&str; 4] = ["typescript", "tsx", "javascript", "python"];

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
fn links_sort_is_numeric_by_line() {
    let mut lines = vec![""; 100];
    lines[0] = r#"import express from "express"; const app = express();"#;
    for line in [9, 10, 100] {
        lines[line - 1] = r#"app.get("/x", h); fetch("/x"); fetch("/y");"#;
    }
    let report = source("a.ts", &lines.join("\n"));
    assert_eq!(
        report
            .route
            .iter()
            .map(|r| r.at.as_str())
            .collect::<Vec<_>>(),
        ["a.ts:9:1", "a.ts:10:1", "a.ts:100:1"]
    );
    assert_eq!(report.client.len(), 6);
    assert_eq!(report.link.len(), 9);
    assert_eq!(report.unmatched.len(), 3);
    for (i, line) in [9, 10, 100].into_iter().enumerate() {
        assert_eq!(report.client[2 * i].at, format!("a.ts:{line}:19"));
        assert_eq!(report.unmatched[i].client, format!("a.ts:{line}:32"));
        for (j, route) in report.route.iter().enumerate() {
            let link = &report.link[3 * i + j];
            assert_eq!(link.client, report.client[2 * i].at);
            assert_eq!(link.route, route.at);
        }
    }
    let columns = source("a.ts", r#" fetch("/a"); fetch("/b");"#);
    assert_eq!(columns.client[0].at, "a.ts:1:2");
    assert_eq!(columns.client[1].at, "a.ts:1:15");
}

#[test]
fn links_client_prefix_is_unknown() {
    for (file, code) in [
        (
            "a.ts",
            r#"fetch(`${base}/docs/new`); fetch(`${url}`); fetch("docs/new");"#,
        ),
        (
            "a.py",
            r#"import requests
requests.get(f"{BASE}/docs/new")
requests.get(f"{url}")
requests.get("docs/new")"#,
        ),
    ] {
        let report = source(file, code);
        assert_eq!(report.client.len(), 3);
        for client in report.client {
            assert_eq!(client.status, "unknown");
            assert_eq!(client.cause, "DynamicPath");
            assert!(client.path.is_empty());
        }
        assert!(report.link.is_empty() && report.unmatched.is_empty());
    }
}

#[test]
fn links_python_class_scope_skipped_in_methods() {
    let report = source(
        "a.py",
        r#"from fastapi import FastAPI
app = object()
class C:
    app = FastAPI()
    @app.get("/direct")
    def direct(self): pass
    def method(self):
        @app.get("/cls")
        def nested(): pass
"#,
    );
    assert_eq!(report.route.len(), 1);
    assert_eq!(report.route[0].path, "/direct");
    assert_eq!(report.route[0].status, "static");
}

#[test]
fn links_fixtures_match_expected() {
    for lang in LANGS {
        let expected =
            fs::read_to_string(Path::new(ROOT).join(lang).join("expected.toml")).unwrap();
        let report = run(&files(lang));
        assert_eq!(report.coverage.scanned[lang], 3);
        assert_eq!(fixture(&report), expected, "{lang}");
    }
}

#[test]
fn links_lookalikes_yield_nothing() {
    for lang in LANGS {
        let mut inputs = files(lang);
        inputs.retain(|(p, _)| p.as_str().starts_with("lookalike."));
        assert_eq!(inputs.len(), 1);
        let report = run(&inputs);
        assert!(
            report.client.is_empty() && report.route.is_empty(),
            "{lang}"
        );
    }
    let report = source("a.js", r#"import fetch from "elsewhere"; fetch("/x");"#);
    assert!(report.client.is_empty());
    for text in [
        r#"function local(require) { const express = require("express"); const app = express(); app.get("/x", read); }"#,
        r#"import type express from "express"; const app = express(); app.post("/x", read);"#,
        r#"import { fetch } from "other"; fetch("/x");"#,
        r#"const {fetch} = services; fetch("/x");"#,
        r#"const axios = require("axios"); axios.get("/x");"#,
    ] {
        let report = source("local.ts", text);
        assert_eq!(report.coverage.scanned["typescript"], 1);
        assert!(
            report.client.is_empty() && report.route.is_empty(),
            "{text}"
        );
    }
}

#[test]
fn skipped_input_does_not_shift_provenance() {
    let report = run(&[
        (RepoPath::new("bad.py").unwrap(), vec![0xff]),
        (RepoPath::new("broken.ts").unwrap(), b"fetch(".to_vec()),
        (
            RepoPath::new("nested/ok.js").unwrap(),
            "/*é*/fetch('/ok')".as_bytes().to_vec(),
        ),
    ]);
    assert_eq!(report.coverage.not_scanned["python"], 1);
    assert_eq!(report.coverage.not_scanned["typescript"], 1);
    assert_eq!(report.client[0].at, "nested/ok.js:1:7");
    assert_eq!(report.client[0].path, "/ok");
}

#[test]
fn route_and_client_uncertainty_is_explicit() {
    let report = source(
        "a.js",
        r#"import express, {Router} from "express";
const router = Router();
const app = express();
router.post("/x", h);
app.get(prefix + "/x", h);
app.post("/x", () => {});
fetch("/x", {method: choice});
fetch("/x", { ...options });
fetch("/x", { "method": "post" });"#,
    );
    assert_eq!(report.route[0].cause, "UnresolvedMount");
    assert_eq!(report.route[1].cause, "DynamicPath");
    assert_eq!(report.route[2].handler, "");
    assert_eq!(
        report
            .client
            .iter()
            .filter(|c| c.cause == "DynamicMethod")
            .count(),
        2
    );
    assert_eq!(report.link.len(), 1);
    let report = source(
        "a.py",
        r#"from flask import Flask
import requests
app = Flask(__name__)
@app.route("/docs/<id>", methods=verbs)
def show(): pass
requests.get(f"/docs/{key}-suffix")"#,
    );
    assert_eq!(report.route[0].cause, "DynamicMethod");
    assert_eq!(report.client[0].cause, "DynamicPath");
    assert!(report.link.is_empty());
}

#[test]
fn links_dynamic_is_unknown_never_linked() {
    for lang in LANGS {
        let report = run(&files(lang));
        for cause in ["DynamicMethod", "DynamicPath"] {
            let c = report.client.iter().find(|c| c.cause == cause).unwrap();
            assert_eq!(c.status, "unknown");
            assert!(!report.link.iter().any(|l| l.client == c.at));
            assert!(!report.unmatched.iter().any(|u| u.client == c.at));
        }
        let r = report
            .route
            .iter()
            .find(|r| r.cause == "UnresolvedMount")
            .unwrap();
        assert_eq!(r.status, "unknown");
        assert!(!report.link.iter().any(|l| l.route == r.at));
    }
}

#[test]
fn links_ambiguous_lists_every_candidate() {
    for lang in LANGS {
        let report = run(&files(lang));
        let candidates: Vec<_> = report
            .link
            .iter()
            .filter(|l| l.status == "ambiguous")
            .collect();
        assert_eq!(candidates.len(), 2);
        assert_eq!(candidates[0].client, candidates[1].client);
        assert_ne!(candidates[0].route, candidates[1].route);
    }
}

#[test]
fn links_wrong_method_and_path_unmatched() {
    for lang in LANGS {
        let report = run(&files(lang));
        for path in ["/docs/1", "/missing", "/{}"] {
            let c = report.client.iter().find(|c| c.path == path).unwrap();
            assert!(report.unmatched.iter().any(|u| u.client == c.at));
        }
    }
}

#[test]
fn links_ts_tsx_js_agree() {
    let text = r#"const express = require("express"); const app = express();
app.all("/x/:id", handler); fetch("/x/42");"#;
    let ts = fixture(&source("a.ts", text));
    assert!(ts.contains("[[link]]"));
    for ext in ["js", "tsx"] {
        let name = format!("a.{ext}");
        assert_eq!(fixture(&source(&name, text)).replace(&name, "a.ts"), ts);
    }
}

#[test]
fn links_output_is_deterministic() {
    let mut inputs = files("typescript");
    inputs.push((
        RepoPath::new("a.ts").unwrap(),
        b"fetch('/docs/new');".to_vec(),
    ));
    let a = run(&inputs);
    assert_eq!(a, run(&inputs));
    inputs.reverse();
    assert_eq!(a, run(&inputs));
    assert!(
        a.link
            .iter()
            .map(|link| {
                let client = a.client.iter().position(|c| c.at == link.client).unwrap();
                let route = a.route.iter().position(|r| r.at == link.route).unwrap();
                (client, route)
            })
            .is_sorted()
    );
}

#[test]
fn cross_language_methods_and_templates() {
    let report = run(&[
        (
            RepoPath::new("client.js").unwrap(),
            br#"fetch("https://svc.invalid:8080/p/1?a=b"); fetch("/P/1");
fetch("/p/1/"); fetch(`/p/x${id}`); fetch('/p/' + id);"#
                .to_vec(),
        ),
        (
            RepoPath::new("server.py").unwrap(),
            br#"from flask import Flask, Blueprint
app = Flask(__name__)
bp = Blueprint("docs", __name__)
@app.route("/p/<int:id>", methods=["GET", "POST"])
def get_doc(): pass
@bp.get("/p/<id>")
def local(): pass"#
                .to_vec(),
        ),
    ]);
    assert_eq!(report.route.len(), 3);
    assert_eq!(report.link.len(), 1);
    assert_eq!(report.link[0].path, "/p/{}");
    assert_eq!(report.unmatched.len(), 2);
    assert_eq!(
        report
            .client
            .iter()
            .filter(|c| c.cause == "DynamicPath")
            .count(),
        2
    );
}

#[test]
fn scopes_and_method_lists() {
    let js = source(
        "a.ts",
        r#"import express from "express";
const app = express();
function local(fetch: Function, app: Map<string, string>) { fetch("/x"); app.get("/y"); }
fetch("/real");"#,
    );
    assert!(js.route.is_empty());
    assert_eq!(js.client.len(), 1);
    let py = source(
        "a.py",
        r#"from fastapi import FastAPI
import requests
app = FastAPI()
@app.api_route("/x", methods=["put", "PATCH"])
async def f(requests): requests.get("/bad")
requests.request("PUT", "/x")"#,
    );
    assert_eq!(py.route.len(), 2);
    assert_eq!(py.client.len(), 1);
    assert_eq!(py.link.len(), 1);
}

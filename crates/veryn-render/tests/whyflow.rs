use serde_json::{Value, json};
use std::collections::BTreeSet;
use veryn_render::whyflow::{Svg, html, svg};

fn item(id: &str, state: Value) -> Value {
    json!({"id":id,"slice_root":{"qualified_symbol":id,"repo_path":"example.ts"},
        "site":{"at":id,"callee_hint":"destination"},"state":state,"evidence":[]})
}

fn report(items: &[Value]) -> Svg {
    svg(&serde_json::to_vec(&json!({"schema":"veryn.analysis/0","obligations":items})).unwrap())
        .unwrap()
}

fn sample() -> Vec<Value> {
    let mut items = vec![
        item("a", json!({"Resolved":"EstablishedUnderModel"})),
        item("b", json!({"Resolved":"BoundedCheckCompleted"})),
        item("c", json!({"Resolved":"ReproducedRegression"})),
        item("d", json!({"Resolved":"ReproducedViolation"})),
        item("e", json!({"Resolved":"StaticCandidate"})),
        item("f", json!({"Conflict":["A","B"]})),
        item("g", json!({"Unknown":["one","two"]})),
        item("h", json!("Unresolved")),
    ];
    items[4]["evidence"] = json!([{"class":"ConventionDeviation"}]);
    items
}

#[test]
fn whyflow_maps_every_class_distinctly() {
    let text = report(&sample()).into_string();
    let mut styles = BTreeSet::new();
    for class in [
        "Established",
        "Bounded",
        "Observed",
        "Possible",
        "Convention",
        "Conflict",
        "Unknown",
        "Unresolved",
    ] {
        let marker = format!("class=\"edge-{class}\"");
        let group = text.split_once(&marker).unwrap().1;
        let dash = group
            .split_once("stroke-dasharray=\"")
            .unwrap()
            .1
            .split('"')
            .next()
            .unwrap();
        assert!(styles.insert(dash), "{class}");
        assert!(text.contains(&format!(">{class}")));
    }
    assert_eq!(text.matches("class=\"legend\"").count(), 8);
    for label in [
        "ReproducedViolation",
        "ReproducedRegression",
        "Unknown: one, two",
    ] {
        assert!(text.contains(label));
    }
}

#[test]
fn whyflow_unrecognized_state_is_unknown() {
    for state in [
        json!("EstablishedUnderModel"),
        json!({"Resolved":"Future"}),
        json!({"Resolved":"EstablishedUnderModel","Unknown":[]}),
        Value::Null,
    ] {
        let text = report(&[item("test", state)]).into_string();
        assert!(text.contains("edge-Unknown") && text.contains("unrecognized state"));
        assert!(!text.contains("edge-Established"));
    }
    assert!(svg(br#"{"schema":"other","obligations":[]}"#).is_err());
}

#[test]
fn whyflow_layout_is_order_independent() {
    let mut items = sample();
    let first = report(&items).into_string();
    items.reverse();
    assert_eq!(first, report(&items).as_str());
    items.rotate_left(3);
    assert_eq!(first, report(&items).as_str());
}

#[test]
fn whyflow_escapes_hostile_strings() {
    let inert = r#"<script>alert(1)</script>" onload="x]]>&amp;javascript:x'"#;
    let mut row = item(inert, json!({"Unknown":[inert]}));
    row["slice_root"]["repo_path"] = json!(inert);
    row["site"]["callee_hint"] = json!(inert);
    let text = report(&[row]).into_string();
    for token in [
        "<script",
        "<foreignObject",
        r#" onload=""#,
        "]]>",
        "href=",
        "&amp;javascript:",
        "https://",
    ] {
        assert!(!text.contains(token), "{token}");
    }
    assert!(text.contains("data-obligation=\"&lt;script&gt;alert(1)&lt;/script&gt;&quot; onload=&quot;x]]&gt;&amp;amp;javascript:x&apos;\""));
    assert_eq!(text.matches("http://").count(), 1);
}

#[test]
fn whyflow_html_has_strict_csp_and_no_script() {
    let page = html(&report(&sample()), None);
    // The base64 SHA-256 was computed independently for these exact UTF-8 bytes.
    let style = page
        .split_once("<style>")
        .unwrap()
        .1
        .split_once("</style>")
        .unwrap()
        .0;
    assert_eq!(
        style,
        "body{background:#eef2f5;color:#183249;font:16px sans-serif;margin:24px}label{margin-right:24px}section{overflow:auto;margin-top:16px}#before:checked~.after,#after:checked~.before{display:none}"
    );
    assert!(page.contains("content=\"default-src 'none'; style-src 'sha256-nea+X3IXO6D9/Rpwlryff53xkaWpmRiOgaSpHBKqHFo='; img-src 'none'; connect-src 'none'; form-action 'none'; base-uri 'none'\""));
    assert_eq!(page.matches("<style>").count(), 1);
    assert!(!page.contains("<script"));
}

#[test]
fn whyflow_before_after_toggle() {
    let page = html(
        &report(&sample()),
        Some(&report(&[item("earlier", json!("Unresolved"))])),
    );
    let (before, after) = page.split_once("<section class=\"after\">").unwrap();
    assert!(before.contains("data-obligation=\"earlier\""));
    assert!(before.contains(":checked") && before.matches("type=\"radio\"").count() == 2);
    assert_eq!(after.matches("data-obligation=").count(), 8);
    let embedded = after.split_once("</section>").unwrap().0;
    assert_eq!(
        blake3::hash(embedded.as_bytes()),
        blake3::hash(report(&sample()).as_str().as_bytes())
    );
    for row in sample() {
        assert!(after.contains(&format!("data-obligation={}", row["id"])));
    }
}

#[test]
fn whyflow_guard_lane_never_silently_empty() {
    assert!(
        report(&[])
            .as_str()
            .contains("no guard data in this report")
    );
    let mut row = item("one", json!("Unresolved"));
    row["evidence"] = json!([{"fact_origins":[{"at":"x","site":{"callee_hint":"recorded"}}],
        "assumptions":["A","B","C","D"],"assumption_checks":{"A":"Held","B":"Violated","C":"NotObserved"}}]);
    let text = report(&[row]).into_string();
    assert_eq!(text.matches("class=\"guard\"").count(), 1);
    assert_eq!(text.matches("class=\"assumption\"").count(), 4);
    for label in [
        "guard fact: recorded",
        "assumption: A",
        "Held",
        "Violated",
        "NotObserved",
        "unchecked",
        "edge-Unresolved",
    ] {
        assert!(text.contains(label), "{label}");
    }
    assert!(!text.contains("class=\"missing\""));
}

#[test]
fn whyflow_near_miss_is_not_a_guard() {
    let mut row = item("one", json!({"Unknown":["missing"]}));
    row["evidence"] = json!([{"near_misses":[{"at":"x","guard":{"callee_hint":"example"}}]}]);
    let text = report(&[row]).into_string();
    assert!(!text.contains("class=\"guard\""));
    assert!(text.contains("no guard data in this report") && text.contains("edge-Unknown"));
    let route = text
        .split_once("edge-Unknown")
        .unwrap()
        .1
        .split_once("</g>")
        .unwrap()
        .0;
    assert_eq!(route.matches("<path ").count(), 2);
}

#[test]
fn whyflow_convention_is_advisory_beside_state() {
    let text = report(&sample()[4..5]).into_string();
    assert_eq!(text.matches("data-obligation=").count(), 1);
    assert!(text.contains("edge-Possible") && text.contains("edge-Convention"));
    assert!(text.contains("Convention (advisory)"));
}

fn project_document() -> Value {
    json!({"schema":"veryn.analysis/1","inputs":{"policy_present":true},"policy_status":"loaded",
        "analysis":{"schema":"veryn.analysis/0","obligations":sample(),"unknowns":[],
            "functions":[{"coverage":"Complete"}],
            "coverage":{"skipped_files":[],"unknown_functions":[],"unmodeled_sinks":[]}},
        "syntax_sinks":[],"syntax_guards":[],
        "coverage":{"matching_available":true,"enumeration_complete":true,"lower_bound":false,
            "unanalyzed_sink_sites":0,"dynamic_calls":0,"unmatched_calls":0,
            "files":[{"status":"indexed","enumeration_complete":true,"causes":[]}]}})
}

fn syntax_document() -> Value {
    let mut p = project_document();
    p["analysis"] = Value::Null;
    let sink = json!({"language":"python","site":{"ordinal":0},"at":"file.py:2:1",
        "callee":"publish","start":10,"end":20,"state":"EstablishedUnderModel"});
    p["syntax_sinks"] = json!([sink, sink]);
    p["coverage"]["unanalyzed_sink_sites"] = json!(2);
    p
}

#[test]
fn whyflow_project_header_matches_3d() {
    let clean = project_document();
    check_header(&clean, "Coverage: complete");
    for (path, value) in [
        ("/analysis/unknowns", json!([{"cause":"DynamicCall"}])),
        ("/analysis/coverage/skipped_files", json!(["a.ts"])),
        ("/analysis/coverage/unmodeled_sinks", json!([{}])),
        ("/analysis/coverage/unknown_functions", json!([{}])),
        ("/analysis/functions/0/coverage", json!("Partial")),
        ("/inputs/policy_present", json!(false)),
        ("/coverage/files/0/causes", json!(["ParseError"])),
        ("/coverage/matching_available", Value::Null),
        ("/coverage/dynamic_calls", json!("0")),
        ("/coverage/lower_bound", json!(true)),
        ("/coverage/enumeration_complete", json!(false)),
        ("/coverage/unanalyzed_sink_sites", json!(1)),
        ("/coverage/unmatched_calls", json!(1)),
        ("/coverage/files/0/status", json!("partial")),
        ("/coverage/files/0/enumeration_complete", json!(false)),
        ("/coverage/files", Value::Null),
        ("/analysis", Value::Null),
        (
            "/syntax_sinks",
            json!([{"language":"python","site":{"ordinal":0},"at":"file.py:2:1","callee":"publish","start":10,"end":20}]),
        ),
        ("/policy_status", json!("no policy")),
    ] {
        let mut p = clean.clone();
        *p.pointer_mut(path).unwrap() = value;
        check_header(&p, "Coverage: partial");
    }
}

fn project_svg(doc: &Value) -> String {
    svg(&serde_json::to_vec(doc).unwrap())
        .unwrap()
        .into_string()
}

const HEADER: &str = r#"<text class="coverage" x="56" y="98">"#;
const SYNTAX: &str =
    r#"<g class="sink syntax" data-state="Unknown" data-cause="UnsupportedLanguage""#;

fn coverage_line(svg: &str) -> &str {
    svg.split_once(HEADER)
        .unwrap()
        .1
        .split_once("</text>")
        .unwrap()
        .0
}

fn check_header(doc: &Value, expected: &str) {
    let text = project_svg(doc);
    let line = coverage_line(&text);
    assert!(line.contains(expected), "{line}");
    let bytes = serde_json::to_vec(doc).unwrap();
    let parsed = veryn_render::view3d::report(&bytes).unwrap();
    assert!(veryn_render::view3d::html(&parsed, None).contains(&format!("<div>{line}</div>")));
}

#[test]
fn whyflow_project_matches_inner() {
    let mut p = project_document();
    p["analysis"] = serde_json::from_str(include_str!(
        "../../../fixtures/ts/cp01_workspace_family/expected.json"
    ))
    .unwrap();
    let inner = project_svg(&p["analysis"]);
    let outer = project_svg(&p);
    assert!(!inner.contains("class=\"coverage\""));
    assert_eq!(outer.matches("<text class=\"coverage\"").count(), 1);
    let line = coverage_line(&outer);
    assert!(line.contains("Coverage: partial"));
    let desc_end = "</desc><rect ";
    let title_end = ">WhyFlow</text>";
    assert_eq!(inner.matches(desc_end).count(), 1);
    assert_eq!(inner.matches(title_end).count(), 1);
    let expected = inner
        .replace(desc_end, &format!(" {line}{desc_end}"))
        .replace(title_end, &format!("{title_end}{HEADER}{line}</text>"));
    assert_eq!(outer, expected);
}

#[test]
fn whyflow_project_syntax_sinks_unknown() {
    let mut p = syntax_document();
    p["analysis"] = project_document()["analysis"].take();
    let text = project_svg(&p);
    assert_eq!(text.matches(SYNTAX).count(), 2);
    assert_eq!(
        text.matches(SYNTAX).count(),
        p["syntax_sinks"].as_array().unwrap().len()
    );
    for part in text.split(SYNTAX).skip(1) {
        let group = part.split_once("</g>").unwrap().0;
        assert!(group.contains(r##"stroke="#52667c" stroke-dasharray="3 3""##));
        assert!(group.contains("<title>Unknown (UnsupportedLanguage): "));
        assert!(group.contains(">Unknown (UnsupportedLanguage)</text>"));
        assert!(!group.contains("#00765f") && !group.contains("EstablishedUnderModel"));
    }
    assert_eq!(text.matches("data-obligation=").count(), sample().len());
    assert!(coverage_line(&text).contains("Coverage: partial"));
    assert!(coverage_line(&text).contains("Syntax-only sinks: 2"));
}

#[test]
fn whyflow_project_no_analysis() {
    let mut p = syntax_document();
    for count in [2, 0] {
        let text = project_svg(&p);
        assert_eq!(text.matches(SYNTAX).count(), count);
        let missing = "<g class=\"missing\"";
        assert_eq!(text.matches(missing).count(), 1);
        let card = text
            .split_once(missing)
            .unwrap()
            .1
            .split_once("</g>")
            .unwrap()
            .0;
        assert!(card.contains("no guard data in this report"));
        assert!(!text.contains("data-obligation="));
        let line = coverage_line(&text);
        assert!(line.contains("Coverage: partial") && line.contains("No deep analysis ran."));
        if count == 2 {
            assert!(line.contains("Syntax-only sinks: 2 | Unanalyzed sink sites: 2"));
        }
        p["syntax_sinks"] = json!([]);
    }
}

#[test]
fn whyflow_project_text_inert() {
    let mut p = syntax_document();
    let label = "\r\n\u{2028}\u{2029}\u{202e}\u{2066}\u{200f}\u{61c}\u{7f}\u{85}</svg><script>&\"'";
    for field in ["callee", "at"] {
        p["syntax_sinks"][0][field] = json!(label);
    }
    let text = project_svg(&p);
    assert!(!text.contains("<script"));
    assert_eq!(text.matches("</svg>").count(), 1);
    assert!(text.ends_with("</svg>\n"));
    assert!(
        !text
            .strip_suffix('\n')
            .unwrap()
            .chars()
            .any(|c| c.is_control()
                || matches!(c, '\u{2028}' | '\u{2029}' | '\u{61c}' | '\u{200e}' | '\u{200f}' |
            '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
    );
    assert!(text.contains("&lt;/svg&gt;&lt;script&gt;&amp;&quot;&apos;"));
    let mut plain = item("a", json!("Unresolved"));
    plain["site"]["callee_hint"] = json!("call\u{202e}");
    assert!(!report(&[plain]).into_string().contains('\u{202e}'));
}

fn shared_file(items: &[Value]) -> Value {
    let mut inner = project_document()["analysis"].take();
    inner["obligations"] = json!(items);
    json!({"grammar":"python","report":inner,"unmatched":[],"failure":null})
}

fn shared_project() -> Value {
    let mut doc = project_document();
    doc["analysis"]["obligations"] = json!([]);
    doc["shared"] = json!({"a.py": shared_file(&[])});
    doc
}

fn unmatched(causes: Value) -> Value {
    json!({"language":"python","callee":"save","site":1,"at":"a.py:5","start":3,"end":7,"causes":causes})
}

#[test]
fn whyflow_shared_obligations_drawn_with_own_state() {
    let mut doc = shared_project();
    doc["analysis"]["obligations"] =
        json!([item("deep", json!({"Resolved":"EstablishedUnderModel"}))]);
    doc["shared"]["a.py"] = shared_file(&[item("a", json!({"Unknown":["UnsupportedResolution"]}))]);
    doc["shared"]["b.py"] = shared_file(&[item("b", json!({"Resolved":"StaticCandidate"}))]);
    let text = project_svg(&doc);
    assert_eq!(text.matches("data-obligation=").count(), 3);
    for (id, class) in [("deep", "Established"), ("a", "Unknown"), ("b", "Possible")] {
        let (_, rest) = text
            .split_once(&format!(r#"data-obligation="{id}""#))
            .unwrap();
        let group = rest.split_once("</g></g>").unwrap().0;
        assert!(group.contains(&format!(r#"class="edge-{class}""#)));
        if class == "Unknown" {
            assert!(!group.contains("edge-Established"));
        }
    }
}

#[test]
fn whyflow_shared_unmatched_is_unknown_with_causes() {
    let mut doc = shared_project();
    let short = ["A", "B"];
    let long = ["DynamicCall", "UnsupportedResolution", "C", "D", "E"];
    doc["shared"]["a.py"]["unmatched"] = json!([unmatched(json!(short)), unmatched(json!(long))]);
    let text = project_svg(&doc);
    assert!(!text.contains("data-obligation="));
    assert!(text.contains(r#"class="missing""#));
    assert_eq!(text.matches(r#"class="sink shared""#).count(), 2);
    for causes in [short.join(", "), long.join(", ")] {
        let prefix = format!(r#"class="sink shared" data-state="Unknown" data-cause="{causes}""#);
        let card = text
            .split_once(&prefix)
            .unwrap()
            .1
            .split_once("</g>")
            .unwrap()
            .0;
        assert!(card.contains(&format!(
            "<title>Unknown ({causes}): python: save a.py:5</title>"
        )));
        assert!(card.contains(r#"stroke-dasharray="3 3""#));
        assert!(!card.contains("UnsupportedLanguage"));
        if causes == short.join(", ") {
            assert!(card.ends_with(">Unknown (A, B)</text>"));
        } else {
            assert!(card.ends_with(">Unknown (DynamicCall, UnsupportedR...</text>"));
        }
    }
}

#[test]
fn whyflow_shared_failure_visible_without_sinks() {
    let mut doc = shared_project();
    doc["analysis"] = Value::Null;
    for (path, failure) in [("a.py", "Compile"), ("b.py", "Panic")] {
        doc["shared"][path] =
            json!({"grammar":"python","report":null,"failure":failure,"unmatched":[]});
    }
    let text = project_svg(&doc);
    assert_eq!(text.matches(r#"class="sink file""#).count(), 2);
    for (failure, path, cause) in [
        ("Compile", "a.py", "UnsupportedResolution"),
        ("Panic", "b.py", "FrontendPanic"),
    ] {
        let prefix = format!(r#"class="sink file" data-state="Unknown" data-cause="{cause}""#);
        let card = text
            .split_once(&prefix)
            .unwrap()
            .1
            .split_once("</g>")
            .unwrap()
            .0;
        assert!(card.contains(&format!(
            "<title>Unknown ({cause}): python: analysis failed ({failure}) {path}</title>"
        )));
        assert!(card.contains(r#"stroke-dasharray="3 3""#));
        assert!(card.ends_with(&format!(">Unknown ({cause})</text>")));
    }
    assert!(coverage_line(&text).contains("Coverage: partial"));
    assert!(text.contains("Failed shared files: 2"));
    assert!(text.contains(r#"class="missing""#));
    assert!(!text.contains("data-obligation="));
}

#[test]
fn whyflow_shared_header_matches_3d() {
    let check = |doc: &Value| {
        let text = project_svg(doc);
        assert_eq!(text.matches(r#"<text class="coverage""#).count(), 2);
        let first = coverage_line(&text);
        let second = text
            .split_once(r#"<text class="coverage" x="56" y="112">"#)
            .unwrap()
            .1
            .split_once("</text>")
            .unwrap()
            .0;
        assert!(second.starts_with("Shared files: "));
        for line in [first, second] {
            assert!(line.chars().count() * 8 + 56 <= 1320, "{line}");
        }
        let parsed = veryn_render::view3d::report(&serde_json::to_vec(doc).unwrap()).unwrap();
        let page = veryn_render::view3d::html(&parsed, None);
        assert!(page.contains(&format!("<div>{first} | {second}</div>")));
    };
    let clean = shared_project();
    check(&clean);
    for (path, value) in [
        (
            "/shared/a.py/unmatched",
            json!([unmatched(json!(["DynamicCall"]))]),
        ),
        (
            "/shared/a.py",
            json!({"grammar":"python","failure":"Compile","report":null,"unmatched":[]}),
        ),
        ("/shared/a.py/report/unknowns", json!([{}])),
        (
            "/shared/a.py/report/coverage/skipped_files",
            json!(["a.py"]),
        ),
        ("/shared/a.py/report/coverage/unmodeled_sinks", json!([{}])),
        (
            "/shared/a.py/report/coverage/unknown_functions",
            json!([{}]),
        ),
        ("/shared/a.py/report/functions/0/coverage", json!("Partial")),
        ("/analysis", Value::Null),
    ] {
        let mut doc = clean.clone();
        *doc.pointer_mut(path).unwrap() = value;
        check(&doc);
    }
}

#[test]
fn whyflow_shared_malformed_refused() {
    let mut missing = shared_file(&[]);
    missing.as_object_mut().unwrap().remove("failure");
    let mut extra = shared_file(&[]);
    extra["extra"] = json!(true);
    let mut no_causes = unmatched(json!([]));
    no_causes.as_object_mut().unwrap().remove("causes");
    for (path, value) in [
        ("/shared", Value::Null),
        ("/shared", json!({})),
        ("/shared", json!([])),
        ("/shared/a.py", missing),
        ("/shared/a.py", extra),
        ("/shared/a.py/grammar", json!(1)),
        ("/shared/a.py/report", Value::Null),
        ("/shared/a.py/failure", json!("Panic")),
        (
            "/shared/a.py",
            json!({"grammar":"python","report":null,"failure":"Other","unmatched":[]}),
        ),
        ("/shared/a.py/unmatched", json!({})),
        ("/shared/a.py/unmatched", json!([no_causes])),
        ("/shared/a.py/unmatched", json!([unmatched(json!([]))])),
        (
            "/shared/a.py/unmatched",
            json!([unmatched(json!(["A", 7]))]),
        ),
        ("/shared/a.py/report/schema", json!("veryn.analysis/1")),
    ] {
        let mut doc = shared_project();
        *doc.pointer_mut(path).unwrap() = value;
        check_error(&doc);
    }
    let mut duplicate = shared_project();
    let entry = item("same", json!("Unresolved"));
    duplicate["analysis"]["obligations"] = json!([entry]);
    duplicate["shared"]["a.py"] = shared_file(&[entry]);
    check_error(&duplicate);

    fn check_error(doc: &Value) {
        let bytes = serde_json::to_vec(doc).unwrap();
        let expected = veryn_render::view3d::report(&bytes).err().unwrap();
        assert_eq!(svg(&bytes).err().unwrap(), expected);
    }
}

#[test]
fn whyflow_shared_text_inert() {
    let mut doc = shared_project();
    let label = "\r\n\u{2028}\u{2029}\u{202e}\u{2066}\u{200f}\u{61c}\u{7f}\u{85}</svg><script>&\"'";
    let cause = format!("{}&tail", "x".repeat(24));
    let mut row = unmatched(json!([cause, label]));
    for field in ["callee", "at"] {
        row[field] = json!(label);
    }
    doc["shared"]["a.py"]["unmatched"] = json!([row]);
    doc["shared"][label] = json!({"grammar":label,"report":null,"failure":"Panic","unmatched":[]});
    let text = project_svg(&doc);
    assert!(text.contains(&format!(">Unknown ({}&amp;...</text>", "x".repeat(24))));
    assert!(!text.contains("<script"));
    assert_eq!(text.matches("</svg>").count(), 1);
    assert!(text.ends_with("</svg>\n"));
    assert!(
        !text
            .strip_suffix('\n')
            .unwrap()
            .chars()
            .any(|c| c.is_control()
                || matches!(c, '\u{2028}' | '\u{2029}' | '\u{61c}' | '\u{200e}' | '\u{200f}' |
            '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
    );
    assert!(text.contains("&lt;/svg&gt;&lt;script&gt;&amp;&quot;&apos;"));
}

#[test]
fn whyflow_shared_agrees_with_3d() {
    let mut doc = shared_project();
    doc["analysis"]["obligations"] = json!([item("deep", json!("Unresolved"))]);
    doc["syntax_sinks"] = json!([syntax_document()["syntax_sinks"][0]]);
    doc["shared"]["a.py"] = shared_file(&[item("shared", json!({"Unknown":["A"]}))]);
    doc["shared"]["a.py"]["unmatched"] = json!([unmatched(json!(["FrontendPanic"]))]);
    doc["shared"]["b.py"] =
        json!({"grammar":"python","report":null,"failure":"Panic","unmatched":[]});
    let text = project_svg(&doc);
    let parsed = veryn_render::view3d::report(&serde_json::to_vec(&doc).unwrap()).unwrap();
    let model = veryn_render::view3d::model(&parsed, None);
    let mut causes: Vec<_> = text
        .split(r#"data-state="Unknown" data-cause=""#)
        .skip(1)
        .map(|rest| rest.split_once('"').unwrap().0)
        .collect();
    let mut expected: Vec<_> = model["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|node| node["syntax"] == true)
        .map(|node| node["cause"].as_str().unwrap())
        .collect();
    causes.sort_unstable();
    expected.sort_unstable();
    assert_eq!(causes.len(), 3);
    assert_eq!(causes, expected);
    assert_eq!(
        text.matches("data-obligation=").count(),
        model["edges"].as_array().unwrap().len()
    );
}

fn description(image: &str) -> &str {
    assert_eq!(image.matches("<desc").count(), 1);
    assert_eq!(image.matches("</desc>").count(), 1);
    let body = image.split_once('>').unwrap().1;
    let (text, rest) = body
        .strip_prefix("<title>WhyFlow</title><desc>")
        .unwrap()
        .split_once("</desc>")
        .unwrap();
    assert!(rest.starts_with("<rect "));
    assert!(!text.contains('<'));
    assert!(!image.contains(" id="));
    text
}

const COLUMNS: &str =
    "From left to right, the columns show entrypoints, guards or assumptions, and sinks.";

#[test]
fn whyflow_description_counts_cards_and_obligations() {
    let mut first = item("one", json!("Unresolved"));
    first["evidence"] = json!([{"fact_origins":[{"at":"x","site":{"callee_hint":"recorded"}}]}]);
    let mut second = item("two", json!({"Unknown":["UnsupportedResolution"]}));
    second["slice_root"] = first["slice_root"].clone();
    let rows = [first, second];
    let image = report(&rows).into_string();
    assert_eq!(image, report(&rows).as_str());
    assert_eq!(image.matches(r#"class="entry""#).count(), 1);
    assert_eq!(image.matches(r#"class="sink""#).count(), 2);
    assert!(image.contains(r#"class="missing""#));
    assert!(image.contains("<title>guard fact: recorded x</title>"));
    assert!(image.contains("<title>one: Unresolved</title>"));
    assert!(image.contains("<title>two: Unknown: UnsupportedResolution</title>"));
    let text = description(&image);
    assert!(!text.contains("no guard data in this report"));
    assert_eq!(
        text,
        format!("{COLUMNS} This drawing shows 4 cards and 2 obligations.")
    );
}

#[test]
fn whyflow_description_no_data() {
    let image = report(&[]).into_string();
    assert_eq!(image, report(&[]).as_str());
    assert_eq!(
        description(&image),
        format!(
            "{COLUMNS} This drawing shows 0 cards and 0 obligations. There is no guard data in this report."
        )
    );
    assert!(image.contains("<title>no guard data in this report </title>"));
}

#[test]
fn whyflow_description_shared_summary() {
    let mut doc = shared_project();
    doc["shared"]["a.py"]["unmatched"] = json!([unmatched(json!(["DynamicCall"]))]);
    let image = project_svg(&doc);
    assert_eq!(image, project_svg(&doc));
    let shared = "Shared files: 1 | Failed shared files: 0 | Unmatched shared sinks: 1";
    assert!(image.contains(&format!(">{shared}</text>")));
    assert!(image.contains("<title>Unknown (DynamicCall): python: save a.py:5</title>"));
    assert_eq!(
        description(&image),
        format!(
            "{COLUMNS} This drawing shows 1 card and 0 obligations. There is no guard data in this report. {} | {shared}",
            coverage_line(&image)
        )
    );
}

#[test]
fn whyflow_description_two_images() {
    let before = report(&[item("earlier", json!("Unresolved"))]);
    let after = svg(&serde_json::to_vec(&project_document()).unwrap()).unwrap();
    assert_eq!(
        description(before.as_str()),
        format!("{COLUMNS} This drawing shows 2 cards and 1 obligation.")
    );
    assert_eq!(
        description(after.as_str()),
        format!(
            "{COLUMNS} This drawing shows 16 cards and 8 obligations. {}",
            coverage_line(after.as_str())
        )
    );
    let pair = html(&after, Some(&before));
    assert_eq!(pair, html(&after, Some(&before)));
    assert_eq!(pair.matches("<desc>").count(), 2);
    assert_eq!(pair.matches(" id=").count(), 2);
    for (name, image) in [("before", &before), ("after", &after)] {
        assert_eq!(pair.matches(&format!(r#" id="{name}""#)).count(), 1);
        assert!(pair.contains(&format!(
            r#"<section class="{name}">{}</section>"#,
            image.as_str()
        )));
    }
    let single = html(&after, None);
    assert_eq!(single.matches("<desc>").count(), 1);
    assert!(single.contains(after.as_str()));
}

const VIEWPORT: &str = r#"<meta name="viewport" content="width=device-width, initial-scale=1">"#;

fn has_device_width(page: &str) -> bool {
    let head = page
        .split_once("<head>")
        .and_then(|(_, rest)| rest.split_once("</head>"));
    page.matches(r#"name="viewport""#).count() == 1
        && head.is_some_and(|(head, _)| head.contains(&format!("{VIEWPORT}<title>WhyFlow</title>")))
}

#[test]
fn whyflow_html_device_width() {
    let after = report(&sample());
    let before = report(&sample()[..2]);
    for page in [html(&after, None), html(&after, Some(&before))] {
        assert!(has_device_width(&page));
    }
}

#[test]
fn whyflow_html_rejects_viewport_drift() {
    let page = html(&report(&sample()), None);
    assert!(has_device_width(&page));
    let absent = page.replacen(VIEWPORT, "", 1);
    assert!(!has_device_width(&absent));
    assert!(!has_device_width(&page.replacen(
        VIEWPORT,
        &VIEWPORT.repeat(2),
        1
    )));
    assert!(!has_device_width(&absent.replacen(
        "<body>",
        &format!("<body>{VIEWPORT}"),
        1
    )));
    assert!(!has_device_width(&page.replacen(
        "width=device-width",
        "width=1024",
        1
    )));
    assert!(!has_device_width(&page.replacen(
        "initial-scale=1",
        "initial-scale=1, maximum-scale=1",
        1
    )));
}

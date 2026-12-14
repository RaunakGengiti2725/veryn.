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

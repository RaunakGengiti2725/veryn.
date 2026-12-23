use super::*;
use serde_json::json;

fn changed() -> Value {
    json!({
        "path":"src/units.ts","hop":0,"change":"modified","language":"typescript",
        "symbols_state":"read","hunks_state":"complete",
        "symbols":[
            {"name":"scale","change":"modified","kind":"function","base_line":2,"head_line":2},
            {"name":"oldUnits","change":"deleted","kind":"function","base_line":19},
            {"name":"units","change":"added","kind":"function","head_line":20}
        ],
        "hunks":[{"base_start":3,"base_lines":3,"head_start":3,"head_lines":4,
                  "lines":[" let n = 0;", "-oldUnits(n);", "+units(n);", "+save(n);", " return n;", "\\ No newline at end of file"]}]
    })
}

#[test]
fn functions_and_lines_use_the_correct_side() {
    let s = changes(&changed(), &[]);
    for name in ["scale", "oldUnits", "units"] {
        assert!(s.contains(name));
    }
    assert!(s.contains("−4</span>oldUnits(n);"));
    assert!(s.contains("+4</span>units(n);"));
    assert!(s.contains("+5</span>save(n);"));
    assert!(!s.contains("let n") && !s.contains("No newline"));
}

#[test]
fn new_files_and_deletions_allow_an_empty_side() {
    for (before, after, line, expected) in [
        (0, 1, "+new();", "+1</span>new();"),
        (1, 0, "-old();", "−1</span>old();"),
    ] {
        let mut node = changed();
        node["hunks"] = json!([{"base_start":before,"base_lines":before,
            "head_start":after,"head_lines":after,"lines":[line]}]);
        assert!(changes(&node, &[]).contains(expected));
    }
}

#[test]
fn withhold_unanalyzed_or_malformed_excerpts() {
    for (key, value) in [
        ("language", json!(null)),
        ("hunks_state", json!("binary")),
        ("path", json!(".env.local")),
        ("path", json!("src/units.d.ts")),
        ("symbols", Value::Null),
        ("hunks", Value::Null),
    ] {
        let mut node = changed();
        node[key] = value;
        let s = changes(&node, &[]);
        assert!(!s.contains("scale") && !s.contains("oldUnits"));
        assert!(s.contains("unavailable"));
    }
    for (key, value) in [
        ("head_lines", json!(5)),
        ("base_start", json!(0)),
        ("head_start", json!(u64::MAX)),
        ("lines", json!(["-oldUnits(n);", "?unexpected"])),
    ] {
        let mut node = changed();
        node["hunks"][0][key] = value;
        let s = changes(&node, &[]);
        assert!(s.contains("unavailable") && !s.contains("oldUnits(n);"));
    }
}

#[test]
fn static_text_is_escaped_and_incomplete_evidence_is_explicit() {
    let mut node = changed();
    node["symbols"][0]["name"] = json!("A<B>");
    node["hunks"][0]["lines"][1] = json!("-if (x < y && n > 0)");
    node["symbols_state"] = json!("partial");
    node["hunks_state"] = json!("cut");
    let s = changes(&node, &[]);
    assert!(s.contains("A&lt;B&gt;"));
    assert!(s.contains("x &lt; y &amp;&amp; n &gt; 0"));
    assert!(s.contains("incomplete") && s.contains("truncated"));
    node["symbols_state"] = json!("parse_error");
    assert!(!changes(&node, &[]).contains("A&lt;B&gt;"));
}

fn signal() -> Value {
    json!({"kind":"check_removed","at":"src/units.ts:4","path":"src/units.ts",
        "function":"scale","check":{"side":"base","line":4},
        "write":{"side":"head","line":4},"text":"Review <scale> & the units"})
}

#[test]
fn decorator_above_the_name_uses_the_reported_function() {
    let mut n = changed();
    n["symbols"][0]["base_line"] = json!(5);
    n["symbols"][0]["base_end_line"] = json!(12);
    let s = signal();
    assert_eq!(owner(&n, &[&s], 0, 4), Some(0));
    let output = changes(&n, &[&s]);
    let first = output
        .split_once("scale")
        .unwrap()
        .1
        .split_once("oldUnits</bdi>")
        .unwrap()
        .0;
    assert!(first.contains("oldUnits(n);"));
    let duplicate = n["symbols"][0].clone();
    n["symbols"].as_array_mut().unwrap().push(duplicate);
    assert_eq!(owner(&n, &[&s], 0, 4), None);
}

#[test]
fn unresolved_function_does_not_borrow_an_enclosing_declaration() {
    let mut n = changed();
    n["symbols"][0]["base_end_line"] = json!(10);
    let mut s = signal();
    s["function"] = json!("unknownCallback");
    assert_eq!(owner(&n, &[&s], 0, 4), Some(3));
    assert!(changes(&n, &[&s]).contains("unknownCallback</bdi>"));
    assert_eq!(owner(&n, &[], 0, 4), Some(0));
    assert_eq!(owner(&n, &[], 1, 4), None);
}

#[test]
fn both_sides_record_only_head_names_and_an_unnamed_default_is_not_a_function() {
    let edge = json!({"kind":"import","side":"both","names":["default","a b","a<b>"]});
    let html = imports(&[edge]);
    assert!(html.contains("Imports the default export"));
    assert!(!html.contains("<bdi>default</bdi>"));
    assert!(html.contains("a b") && html.contains("a&lt;b&gt;"));
    assert_eq!(html.matches(r#"class="uses added""#).count(), 3);
}

#[test]
fn innermost_range_owns_lines_but_a_signal_can_name_an_unlisted_method() {
    let mut n = changed();
    n["symbols"] = json!([
        {"name":"Billing","base_line":1,"base_end_line":20},
        {"name":"Billing.refund","base_line":4,"base_end_line":10}
    ]);
    assert_eq!(owner(&n, &[], 0, 5), Some(1));
    assert_eq!(owner(&n, &[], 0, 15), Some(0));
    let mut s = signal();
    s["function"] = json!("Billing.retry");
    assert_eq!(owner(&n, &[&s], 0, 4), Some(2));
}

#[test]
fn names_only_come_from_import_edges() {
    let edge = json!({"from":"u","to":"lib","kind":"import","side":"head","line":2,"names":["a<b>","scale"]});
    assert!(imports(std::slice::from_ref(&edge)).contains("a&lt;b&gt;"));
    for (k, v) in [
        ("kind", json!("passage")),
        ("side", json!("other")),
        ("names", json!([])),
        ("names", Value::Null),
    ] {
        let mut other = edge.clone();
        other[k] = v;
        assert!(imports(&[other]).is_empty());
    }
}

#[test]
fn one_card_per_signal_uses_the_producer_text_and_never_asserts_a_pass() {
    let node = changed();
    let mut lanes: [Vec<super::super::Card<'_>>; 3] = Default::default();
    lanes[1].push(super::super::file_card(0, &node, false).unwrap().1);
    let files = std::collections::BTreeMap::from([("src/units.ts", &node)]);
    let mut rows = vec![];
    for kind in [
        "check_removed",
        "check_moved",
        "check_replaced",
        "check_added",
        "future",
    ] {
        let mut s = signal();
        s["kind"] = json!(kind);
        rows.push(s);
    }
    let doc = json!({"signals":rows,"graph":{"nodes":[node]}});
    prepare(&doc, &mut lanes, &files);
    assert_eq!(lanes[2].len(), 5);
    for card in &lanes[2] {
        assert_eq!(card.path, "src/units.ts:4");
        assert!(
            card.preview
                .contains("Review &lt;scale&gt; &amp; the units")
        );
        assert_ne!(card.tone, super::super::Green);
    }
    for card in &lanes[2][..3] {
        assert!(card.preview.contains(r#"data-file="n0" data-unit="0""#));
        assert_eq!(card.tone, super::super::Red);
    }
    assert_eq!(lanes[2][3].tone, super::super::Neutral);
    assert_eq!(lanes[2][4].tone, super::super::Gray);
}

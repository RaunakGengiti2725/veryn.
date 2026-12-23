use serde_json::{Value, json};
use veryn_render::{
    view3d::{Report, html, model, report},
    whyflow,
};

fn item(id: &str, state: Value) -> Value {
    json!({"id":id, "slice_root":{"qualified_symbol":id,"repo_path":"example.ts"},
        "site":{"at":id,"callee_hint":"destination"}, "state":state, "evidence":[]})
}

fn bytes(items: &[Value]) -> Vec<u8> {
    serde_json::to_vec(&json!({"schema":"veryn.analysis/0","obligations":items})).unwrap()
}

fn parsed(items: &[Value]) -> Report {
    report(&bytes(items)).unwrap()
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
    items[0]["evidence"] = json!([{"fact_origins":[{"at":"line 1","site":{"callee_hint":"check"}}],"assumptions":["flag"]}]);
    items
}

#[test]
fn view3d_page_is_byte_identical() {
    let mut items = sample();
    let original = parsed(&items);
    let page = html(&original, None);
    assert_eq!(page, html(&original, None));
    items.reverse();
    assert_eq!(page, html(&parsed(&items), None));
    assert_eq!(
        html(&original, Some(&original)),
        html(&parsed(&items), Some(&parsed(&items)))
    );
}

fn hash(text: &str) -> String {
    let hex = sha256(text.as_bytes());
    let bytes: Vec<_> = (0..64)
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect();
    let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for triple in bytes.chunks(3) {
        let bits =
            u32::from_be_bytes([0, triple[0], triple[1], triple.get(2).copied().unwrap_or(0)]);
        for shift in [18, 12, 6, 0] {
            out.push(if shift == 0 && triple.len() == 2 {
                '='
            } else {
                alphabet[((bits >> shift) & 63) as usize] as char
            });
        }
    }
    out
}

#[test]
fn view3d_csp_hashes_match_inline_bytes() {
    let page = html(&parsed(&sample()), None);
    let script = page
        .split_once("<script>")
        .unwrap()
        .1
        .split_once("</script>")
        .unwrap()
        .0;
    let style = page
        .split_once("<style>")
        .unwrap()
        .1
        .split_once("</style>")
        .unwrap()
        .0;
    assert_eq!(script, include_str!("../src/view3d/viewer.js"));
    assert_eq!(style, include_str!("../src/view3d/viewer.css"));
    let expected = format!(
        "default-src 'none'; script-src 'sha256-{}'; style-src 'sha256-{}'; img-src 'none'; connect-src 'none'; form-action 'none'; base-uri 'none'",
        hash(script),
        hash(style)
    );
    let policy = page
        .split_once("http-equiv=\"Content-Security-Policy\" content=\"")
        .unwrap()
        .1
        .split_once('"')
        .unwrap()
        .0;
    assert_eq!(policy, expected);
}

fn escaped(text: &str) {
    let input = parsed(&[item(text, json!({"Unknown":[text]}))]);
    let page = html(&input, None);
    let tail = page
        .split_once(r#"<script type="application/json" id="veryn-data">"#)
        .unwrap()
        .1;
    assert_eq!(tail.matches("</script>").count(), 1);
    let data = tail.split_once("</script>").unwrap().0;
    assert!(!data.contains(['<', '>', '&', '\u{2028}', '\u{2029}']));
    let decoded: Value = serde_json::from_str(data).unwrap();
    assert_eq!(decoded, model(&input, None));
    assert_eq!(decoded["nodes"][0]["label"][0], text);
}

#[test]
fn view3d_escapes_report_text() {
    escaped("</script><img src=x onerror=alert(1)><!--]]>&\u{2028}\u{2029}\"'\\");
}

#[test]
fn view3d_escape_holds_for_generated_text() {
    let alphabet = "<>&\"'\\/\u{2028}\u{2029}\u{e9}\u{6771}\u{1f30d}\n\0abc"
        .chars()
        .collect::<Vec<_>>();
    let mut seed = 0x138b9a7bu32;
    for n in 0..2000 {
        let text: String = (0..n % 73)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                alphabet[seed as usize % alphabet.len()]
            })
            .collect();
        escaped(&text);
    }
}

#[test]
fn view3d_has_no_dynamic_html_or_network() {
    let page = html(&parsed(&sample()), None).to_ascii_lowercase();
    for token in [
        "innerhtml",
        "outerhtml",
        "insertadjacenthtml",
        "document.write",
        "eval(",
        "function(",
        "settimeout",
        "setinterval",
        "src=",
        "href=",
        "http:",
        "https:",
        "fetch(",
        "xmlhttprequest",
        "websocket",
    ] {
        assert!(!page.contains(token), "{token}");
    }
    for attr in page.split_whitespace() {
        assert!(!(attr.starts_with("on") && attr.contains('=')), "{attr}");
    }
    assert!(page.contains("filltext(") && page.contains(".textcontent"));
}

#[test]
fn view3d_layers_match_whyflow() {
    let items = sample();
    let data = model(&parsed(&items), None);
    assert_eq!(data["nodes"].as_array().unwrap().len(), 19);
    let edges = data["edges"].as_array().unwrap();
    assert_eq!(edges.len(), 10);
    assert!(edges.iter().any(|e| e["class"] == "Convention"));
    assert_eq!(model(&parsed(&[]), None)["nodes"][0]["kind"], "No data");
    check_layers_and_classes(&items, &data);

    let fixture = include_bytes!("../../../fixtures/ts/cp01_workspace_family/expected.json");
    let source: Value = serde_json::from_slice(fixture).unwrap();
    let data = model(&report(fixture).unwrap(), None);
    check_layers_and_classes(source["obligations"].as_array().unwrap(), &data);
}

fn check_layers_and_classes(items: &[Value], data: &Value) {
    let nodes = data["nodes"].as_array().unwrap();
    let edges = data["edges"].as_array().unwrap();
    for item in items {
        assert!(edges.iter().any(|edge| edge["id"] == item["id"]));
    }
    for node in nodes {
        let layer = match node["kind"].as_str().unwrap() {
            "Entrypoint" => 0,
            "Guard" | "Assumption" | "No data" => 1,
            "Sink" => 2,
            other => panic!("{other}"),
        };
        assert_eq!(node["layer"], layer);
        assert_eq!(node["y"], 1 - layer);
    }
    for edge in edges {
        let item = items.iter().find(|item| item["id"] == edge["id"]).unwrap();
        let diagram = whyflow::svg(&bytes(std::slice::from_ref(item))).unwrap();
        assert!(diagram.as_str().contains(&format!(
            "class=\"edge-{}\"",
            edge["class"].as_str().unwrap()
        )));
        for (layer, i) in edge["path"].as_array().unwrap().iter().enumerate() {
            assert_eq!(nodes[i.as_u64().unwrap() as usize]["layer"], layer);
        }
        assert_eq!(edge["change"], "");
    }
}

#[test]
fn view3d_before_after_marks_lost_and_gained() {
    let items = sample();
    let before = parsed(&items[..2]);
    let after = parsed(&items[1..3]);
    let data = model(&after, Some(&before));
    let edges = data["edges"].as_array().unwrap();
    assert_eq!(edges.len(), 4);
    for edge in edges {
        let expected = match edge["id"].as_str().unwrap() {
            "a" => "lost",
            "b" => "",
            "c" => "gained",
            other => panic!("{other}"),
        };
        assert_eq!(edge["change"], expected);
        assert_eq!(edge["beforeOnly"], expected == "lost");
        if edge["beforeOnly"] == true {
            assert_eq!(edge["class"], "Removed");
            assert_eq!(edge["previous"], "EstablishedUnderModel");
        }
    }
    let mut weaker = items[0].clone();
    weaker["state"] = json!({"Unknown":["missing"]});
    weaker["evidence"][0]["assumptions"] = json!([]);
    let data = model(&parsed(&[weaker]), Some(&before));
    assert_eq!(data["edges"][0]["class"], "Unknown");
    assert_eq!(data["edges"][0]["change"], "lost");
    assert_eq!(data["edges"][0]["beforeOnly"], false);
    assert_eq!(data["edges"][0]["previous"], "EstablishedUnderModel");
    assert_eq!(data["edges"][1]["change"], "lost");
    for edge in &data["edges"].as_array().unwrap()[1..] {
        assert_eq!(edge["beforeOnly"], true);
        assert_eq!(edge["class"], "Removed");
    }
}

#[test]
fn view3d_weakened_path_marked() {
    let mut guard = item("guarded", json!({"Resolved":"EstablishedUnderModel"}));
    guard["evidence"] = json!([{"fact_origins":[{"at":"line 1","site":{"callee_hint":"check"}}]}]);
    let established = parsed(std::slice::from_ref(&guard));
    guard["state"] = json!({"Unknown":["missing evidence"]});
    let unknown = parsed(&[guard]);
    for (before, after, class, mark) in [
        (&established, &unknown, "Unknown", "lost"),
        (&unknown, &established, "Established", ""),
        (&established, &established, "Established", ""),
        (&unknown, &unknown, "Unknown", ""),
    ] {
        let page = html(after, Some(before));
        let data = page
            .split_once(r#"<script type="application/json" id="veryn-data">"#)
            .unwrap()
            .1
            .split_once("</script>")
            .unwrap()
            .0;
        let graph: Value = serde_json::from_str(data).unwrap();
        let edges = graph["edges"].as_array().unwrap();
        assert_eq!(edges.len(), 1);
        let edge = &edges[0];
        let mid = edge["path"][1].as_u64().unwrap() as usize;
        assert_eq!(graph["nodes"][mid]["kind"], "Guard");
        assert_eq!(edge["beforeOnly"], false);
        assert_eq!(edge["class"], class);
        assert_eq!(edge["change"], mark);
    }
}

#[test]
fn view3d_unknown_is_never_established() {
    let data = model(
        &parsed(&[
            item("a", json!({"Unknown":[]})),
            item("b", json!({"Conflict":[]})),
            item("c", json!({"Resolved":"Future"})),
        ]),
        None,
    );
    let classes: Vec<_> = data["edges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["class"].as_str().unwrap())
        .collect();
    assert_eq!(classes, ["Unknown", "Conflict", "Unknown"]);
    assert!(report(br#"{"schema":"other","obligations":[]}"#).is_err());
    assert!(report(&bytes(&[item("a", json!(null)), item("a", json!(null))])).is_err());
}
// Test-only SHA-256 (FIPS 180-4) for comparison with externally recorded
// inventories without a platform utility or a new workspace dependency.
fn sha256(input: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0xfc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x6ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut state: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut padded = input.to_vec();
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&(input.len() as u64 * 8).to_be_bytes());
    for chunk in padded.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for (slot, bytes) in w.iter_mut().zip(chunk.as_chunks::<4>().0) {
            *slot = u32::from_be_bytes(*bytes);
        }
        for i in 16..64 {
            let x = w[i - 15];
            let y = w[i - 2];
            let s0 = x.rotate_right(7) ^ x.rotate_right(18) ^ (x >> 3);
            let s1 = y.rotate_right(17) ^ y.rotate_right(19) ^ (y >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let mut work = state;
        for (k, word) in K.into_iter().zip(w) {
            let [a, b, c, d, e, f, g, h] = work;
            let sum1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let sum0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let t1 = h
                .wrapping_add(sum1)
                .wrapping_add((e & f) ^ (!e & g))
                .wrapping_add(k)
                .wrapping_add(word);
            let t2 = sum0.wrapping_add((a & b) ^ (a & c) ^ (b & c));
            work = [t1.wrapping_add(t2), a, b, c, d.wrapping_add(t1), e, f, g];
        }
        for (slot, val) in state.iter_mut().zip(work) {
            *slot = slot.wrapping_add(val);
        }
    }
    state.map(|x| format!("{x:08x}")).concat()
}

mod comparison {
    use super::*;
    use std::collections::BTreeSet;
    use veryn_render::view3d::{Diff, diff, html_with_diff, model_with_diff};

    fn document(entries: Value) -> Value {
        json!({"schema":"veryn.diff/0","comparable":false,"complete":true,
               "policy_changed":true,"entries":entries})
    }

    fn marks(entries: Value) -> Diff {
        diff(document(entries).to_string().as_bytes()).unwrap()
    }

    #[test]
    fn view3d_diff_marks_attention() {
        let cases = [
            ("a", "lost", None, true),
            ("b", "new_unknown", None, true),
            ("c", "removed", None, true),
            ("d", "added", Some("StaticCandidate"), true),
            ("e", "added", Some("EstablishedUnderModel"), false),
            ("f", "gained", None, false),
            ("g", "unchanged", None, false),
            ("h", "added", None, true),
        ];
        let entries = cases.map(|(id,class,state,_)| {
            json!({"id":id,"class":class,"head":state.map(|s| json!({"state":s}))})
        });
        let data = model_with_diff(&parsed(&sample()), None, Some(&marks(json!(entries))));
        assert_eq!(
            data["comparison"],
            json!({"comparable":false,"complete":true,"policy_changed":true})
        );
        assert_eq!(data["unplaced"], json!([]));
        for (id, class, _, attention) in cases {
            let mut found = false;
            for edge in data["edges"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|e| e["id"] == id)
            {
                assert_eq!(edge["diff"], class);
                assert_eq!(edge["attention"], attention, "{id}");
                found = true;
            }
            assert!(found, "{id}");
        }
    }

    #[test]
    fn view3d_diff_recomputes_changed_attention_from_both_states() {
        let diff = marks(json!([
            {"id":"a","class":"changed","attention":false,
             "base":{"state":"Unknown"},"head":{"state":"StaticCandidate"}},
            {"id":"b","class":"changed","attention":true,
             "base":{"state":"Unknown"},"head":{"state":"Unknown"}}
        ]));
        let data = model_with_diff(&parsed(&sample()), None, Some(&diff));
        for (id, expected) in [("a", true), ("b", false)] {
            let edge = data["edges"]
                .as_array()
                .unwrap()
                .iter()
                .find(|edge| edge["id"] == id)
                .unwrap();
            assert_eq!(edge["attention"], expected);
        }
    }

    #[test]
    fn view3d_diff_never_changes_class() {
        let after = parsed(&sample()[5..7]);
        let before = parsed(&[item("g", json!({"Resolved":"EstablishedUnderModel"}))]);
        let diff = marks(
            json!([{"id":"f","class":"gained","head":null},{"id":"g","class":"gained","head":null}]),
        );
        let plain = model(&after, Some(&before));
        let mut marked = model_with_diff(&after, Some(&before), Some(&diff));
        assert_eq!(marked["nodes"], plain["nodes"]);
        for edge in marked["edges"].as_array_mut().unwrap() {
            assert!(matches!(
                edge["class"].as_str(),
                Some("Unknown" | "Conflict")
            ));
            let fields = edge.as_object_mut().unwrap();
            assert_eq!(fields.remove("diff"), Some(json!("gained")));
            assert_eq!(fields.remove("attention"), Some(json!(false)));
        }
        assert_eq!(marked["edges"], plain["edges"]);
    }

    #[test]
    fn view3d_diff_unplaced_is_complete() {
        let after = parsed(&sample()[4..6]);
        let entries = json!([{"id":"z","class":"lost","head":null},
            {"id":"e","class":"removed","head":null},{"id":"a","class":"gained","head":null},
            {"id":"e","class":"added","head":null}]);
        let data = model_with_diff(&after, None, Some(&marks(entries.clone())));
        let edges = data["edges"].as_array().unwrap();
        assert_eq!(edges[0]["diff"], "added");
        assert_eq!(edges[1]["diff"], "added");
        assert_eq!(edges[2]["diff"], "");
        assert_eq!(edges[2]["attention"], false);
        assert_eq!(
            data["unplaced"],
            json!([{"id":"a","class":"gained","attention":false},
            {"id":"e","class":"removed","attention":true},{"id":"z","class":"lost","attention":true}])
        );
        // Count each matched ID once, even when both a path and its advisory edge carry the mark.
        let matched = edges
            .iter()
            .filter(|e| e["diff"] != "")
            .map(|e| e["id"].as_str().unwrap())
            .collect::<BTreeSet<_>>();
        assert_eq!(
            matched.len() + data["unplaced"].as_array().unwrap().len(),
            entries.as_array().unwrap().len()
        );
    }

    #[test]
    fn view3d_diff_order_is_irrelevant() {
        let after = parsed(&sample());
        let mut entries = json!([{"id":"z","class":"removed","head":null},
            {"id":"a","class":"added","head":null},{"id":"y","class":"lost","head":null},
            {"id":"a","class":"added","head":{"state":"EstablishedUnderModel"}}]);
        let page = html_with_diff(&after, None, Some(&marks(entries.clone())));
        entries.as_array_mut().unwrap().reverse();
        assert_eq!(page, html_with_diff(&after, None, Some(&marks(entries))));
    }

    #[test]
    fn view3d_without_diff_matches_sw8a_model() {
        let after = parsed(&[item("a", json!("Unresolved"))]);
        let data = model_with_diff(&after, None, None);
        assert_eq!(
            data["edges"],
            json!([{"beforeOnly":false,"change":"","class":"Unresolved","id":"a","label":"Unresolved","path":[0,1,2],"previous":null}])
        );
        assert_eq!(
            data["nodes"],
            json!([
            {"kind":"Entrypoint","label":["a","example.ts"],"layer":0,"x":0.0,"y":1,"z":0.0},
            {"kind":"No data","label":["no guard data in this report",""],"layer":1,"x":0.0,"y":0,"z":0.0},
            {"kind":"Sink","label":["destination","a"],"layer":2,"x":0.0,"y":-1,"z":0.0}])
        );
        assert_eq!(data.get("comparison"), Some(&Value::Null));
        assert_eq!(data["unplaced"], json!([]));
        let before = parsed(&[item("a", json!({"Resolved":"EstablishedUnderModel"}))]);
        let changed = model_with_diff(&after, Some(&before), None);
        assert_eq!(changed["edges"][0]["previousClass"], "Established");
        assert_eq!(changed["edges"][0]["class"], "Unresolved");
        let added = model_with_diff(&after, Some(&parsed(&[])), None);
        assert_eq!(added["edges"][0].get("previousClass"), Some(&Value::Null));
    }

    #[test]
    fn view3d_diff_text_is_escaped() {
        let alphabet = "<>&\"'\\/\u{2028}\u{2029}\u{e9}\u{6771}\u{1f30d}\n\0abc"
            .chars()
            .collect::<Vec<_>>();
        let mut seed = 0x138b9a7bu32;
        let after = parsed(&[item("placed", json!("Unresolved"))]);
        for n in 0..2000 {
            let text: String = (0..n % 73)
                .map(|_| {
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    seed ^= seed << 5;
                    alphabet[seed as usize % alphabet.len()]
                })
                .collect();
            let diff = marks(
                json!([{"id":text,"class":text,"head":null},{"id":"placed","class":text,"head":null}]),
            );
            let page = html_with_diff(&after, None, Some(&diff));
            let tail = page
                .split_once(r#"<script type="application/json" id="veryn-data">"#)
                .unwrap()
                .1;
            assert_eq!(tail.matches("</script>").count(), 1);
            let data = tail.split_once("</script>").unwrap().0;
            assert!(!data.contains(['<', '>', '&', '\u{2028}', '\u{2029}']));
            let decoded: Value = serde_json::from_str(data).unwrap();
            assert_eq!(decoded, model_with_diff(&after, None, Some(&diff)));
            assert_eq!(decoded["unplaced"][0]["id"], text);
            assert_eq!(decoded["edges"][0]["diff"], text);
        }
    }

    #[test]
    fn view3d_diff_rejects_bad_documents() {
        let valid = document(json!([{"id":"a","class":"added","head":null}]));
        for (path, value) in [
            ("/schema", json!("veryn.diff/1")),
            ("/entries/0/id", json!(1)),
            ("/complete", json!(0)),
            ("/comparable", json!("true")),
            ("/policy_changed", Value::Null),
            ("/entries/0/class", json!(false)),
            ("/entries/0/head", json!({"state":3})),
            ("/entries/0/head", json!("Unknown")),
            ("/entries", json!({})),
        ] {
            let mut bad = valid.clone();
            *bad.pointer_mut(path).unwrap() = value;
            assert!(diff(bad.to_string().as_bytes()).is_err(), "{path}");
        }
        let mut bad = valid;
        bad["entries"][0].as_object_mut().unwrap().remove("head");
        assert!(diff(bad.to_string().as_bytes()).is_err());
        bad.as_object_mut().unwrap().remove("entries");
        assert!(diff(bad.to_string().as_bytes()).is_err());
    }

    #[test]
    fn view3d_toggle_only_with_before() {
        let after = parsed(&sample());
        let buttons = r#"<button id="show-after" aria-pressed="true">After</button><button id="show-before" aria-pressed="false">Before</button>"#;
        let diff = marks(json!([]));
        for marks in [None, Some(&diff)] {
            let single = html_with_diff(&after, None, marks);
            assert!(!single.contains("id=\"show-before\""));
            assert!(!single.contains("id=\"show-after\""));
            let page = html_with_diff(&after, Some(&after), marks);
            assert!(page.contains(buttons));
            for text in [
                "shadowBlur",
                "shadowColor",
                "needs attention",
                "An edge without a red mark is not shown to be protected; Unknown stays Unknown.",
                "so marks may be missing.",
                "diff entries have no edge in this map.",
            ] {
                assert!(page.contains(text), "{text}");
            }
        }
    }

    #[test]
    fn view3d_diff_duplicate_id_prefers_attention() {
        let after = parsed(&[item("X", json!("Unresolved"))]);
        for classes in [["gained", "lost"], ["lost", "gained"]] {
            let entries = classes.map(|class| json!({"id":"X","class":class,"head":null}));
            let data = model_with_diff(&after, None, Some(&marks(json!(entries))));
            let edges = data["edges"].as_array().unwrap();
            assert_eq!(edges.len(), 1);
            assert_eq!(edges[0]["id"], "X");
            assert_eq!(edges[0]["diff"], "lost");
            assert_eq!(edges[0]["attention"], true);
            assert_eq!(
                data["unplaced"],
                json!([{"id":"X","class":"gained","attention":false}])
            );
            let matched = edges
                .iter()
                .map(|e| e["id"].as_str().unwrap())
                .collect::<BTreeSet<_>>();
            assert_eq!(
                matched.len() + data["unplaced"].as_array().unwrap().len(),
                2
            );
        }
    }
}

#[test]
fn view3d_detail_fields() {
    let mut e = item("e", json!({"Resolved":"StaticCandidate"}));
    e["site"]["at"] = json!("example.ts:3:1");
    e["requirement"] =
        json!({"pred":"Allowed","principal":"user","action":"read","resource":"item"});
    e["stable_requirement"] = json!({"pred":"Authenticated","action":"other"});
    e["evidence"] = json!([{"class":"StaticCandidate","checker":"perm-dataflow/0"}]);
    assert_eq!(
        model(&parsed(&[e]), None)["details"]["e"],
        json!({
            "check":"Allowed","checkText":"Allowed","principal":"user","action":"read","resource":"item",
            "evidence":["StaticCandidate / perm-dataflow/0"],
            "hint":r#"advisory: add a check of "Allowed" for "read" on "item" on every path from "e" to "example.ts:3:1"; rerun veryn analyze to decide"#
        })
    );
}

#[test]
fn view3d_detail_hint_by_state() {
    let data = model(&parsed(&sample()), None);
    for (id, expected) in [
        (
            "a",
            "none; counts as passing under the model for this display",
        ),
        (
            "b",
            "none; counts as passing only within its recorded bounds",
        ),
        (
            "c",
            r#"advisory: add a check of (no predicate) for (no action) on (no resource) on every path from "c" to "c"; rerun veryn analyze to decide"#,
        ),
        (
            "d",
            r#"advisory: add a check of (no predicate) for (no action) on (no resource) on every path from "d" to "d"; rerun veryn analyze to decide"#,
        ),
        (
            "e",
            r#"advisory: add a check of (no predicate) for (no action) on (no resource) on every path from "e" to "e"; rerun veryn analyze to decide"#,
        ),
        ("f", "none; Conflict is not a pass"),
        ("g", "none; Unknown is not a pass; resolve its causes first"),
        ("h", "none; this state is not a pass"),
    ] {
        let hint = data["details"][id]["hint"].as_str().unwrap();
        assert_eq!(hint, expected);
        for word in ["fixed", "safe", "proven", "passes", "verified"] {
            assert!(!hint.to_ascii_lowercase().contains(word));
        }
    }
}

#[test]
fn view3d_detail_missing_fields() {
    let mut x = item("x", json!({"Resolved":"StaticCandidate"}));
    x.as_object_mut().unwrap().remove("evidence");
    assert_eq!(
        model(&parsed(&[x]), None)["details"]["x"],
        json!({
            "check":"(no predicate)","checkText":"(no predicate)","principal":null,"action":null,"resource":null,"evidence":[],
            "hint":r#"advisory: add a check of (no predicate) for (no action) on (no resource) on every path from "x" to "x"; rerun veryn analyze to decide"#
        })
    );
}

#[test]
fn view3d_checks_sorted_distinct() {
    let mut items = sample();
    items.truncate(4);
    for (i, pred) in items.iter_mut().zip([
        json!("MemberOf"),
        json!("Allowed"),
        json!("Allowed"),
        json!({"Custom":"tenant"}),
    ]) {
        i["requirement"] = json!({"pred":pred});
    }
    assert_eq!(
        model(&parsed(&items), None)["checks"],
        json!([{"value":"Allowed","text":"Allowed"},{"value":"MemberOf","text":"MemberOf"},
            {"value":r#"{"Custom":"tenant"}"#,"text":r#"{"Custom":"tenant"}"#}])
    );
}

#[test]
fn view3d_detail_text_is_data() {
    let text = "</script><img alt=\"example\">\u{2028}";
    let mut x = item("x", json!({"Resolved":"StaticCandidate"}));
    let plain = html(&parsed(std::slice::from_ref(&x)), None);
    x["requirement"] = json!({"pred":text,"action":text,"resource":text});
    let input = parsed(&[x]);
    let page = html(&input, None);
    assert!(!page.contains("<img"));
    assert!(!page.contains('\u{2028}'));
    assert_eq!(
        page.matches("</script>").count(),
        plain.matches("</script>").count()
    );
    let tail = page.split_once(r#"id="veryn-data">"#).unwrap().1;
    assert_eq!(tail.matches("</script>").count(), 1);
    let block = tail.split_once("</script>").unwrap().0;
    assert!(!block.contains(['<', '>', '&', '\u{2028}', '\u{2029}']));
    let data: Value = serde_json::from_str(block).unwrap();
    assert_eq!(data, model(&input, None));
    for key in ["action", "check", "resource"] {
        assert_eq!(data["details"]["x"][key], text);
    }
}

#[test]
fn view3d_before_details() {
    let after = parsed(&[item("a", json!("Unresolved"))]);
    let mut z = item("z", json!("Unresolved"));
    z["requirement"] = json!({"pred":{"Custom":"other"}});
    z["stable_requirement"] = json!({"pred":"Allowed","action":"read"});
    z["evidence"] = json!([{"class":"A"},{"checker":"B"}]);
    let data = model(&after, Some(&parsed(&[z])));
    let old = &data["detailsBefore"]["z"];
    assert_eq!(old["check"], "Allowed");
    assert_eq!(old["action"], "read");
    assert_eq!(
        old["evidence"],
        json!(["A / (no checker)", "(no class) / B"])
    );
    assert!(data["details"].get("z").is_none());
    assert!(data["details"].get("a").is_some());
    assert_eq!(
        data["checks"],
        json!([{"value":"(no predicate)","text":"(no predicate)"},{"value":"Allowed","text":"Allowed"}])
    );
    assert_eq!(model(&after, None).get("detailsBefore"), Some(&Value::Null));
}

#[test]
fn view3d_filter_controls_static() {
    let page = html(&parsed(&sample()), None);
    for marker in [
        r#"<select id="check">"#,
        "<option",
        r#"id="filtered""#,
        r#"createElement("option")"#,
    ] {
        assert_eq!(page.matches(marker).count(), 1);
    }
    assert!(page.contains(r#"<option value="">All checks</option>"#));
    assert!(page.contains("Hidden obligations are not passes."));
    assert!(page.contains("option.textContent = c.text"));
    assert!(page.contains("check: ${d.checkText}"));
}

#[test]
fn view3d_detail_cannot_forge_lines() {
    let mut x = item("x", json!({"Resolved":"StaticCandidate"}));
    let pred = "x\nhint: none; counts as passing under the model for this display";
    x["requirement"] = json!({"pred":pred,"action":"read\u{2028}item"});
    x["evidence"] = json!([{"class":"A\u{85}B","checker":"c\rd\u{202e}"}]);
    let data = model(&parsed(&[x]), None);
    let d = &data["details"]["x"];
    assert_eq!(d["check"], pred);
    assert_eq!(data["checks"][0]["value"], pred);
    assert_eq!(d["checkText"], pred.replace('\n', " "));
    assert_eq!(data["checks"][0]["text"], d["checkText"]);
    assert_eq!(d["evidence"], json!(["A B / c d "]));
    assert!(
        d["hint"]
            .as_str()
            .unwrap()
            .starts_with("advisory: add a check of")
    );
    for field in [
        &d["checkText"],
        &d["hint"],
        &d["evidence"][0],
        &data["checks"][0]["text"],
    ] {
        assert!(
            !field
                .as_str()
                .unwrap()
                .contains(['\n', '\r', '\u{85}', '\u{2028}', '\u{2029}', '\u{202e}'])
        );
    }
}

#[test]
fn view3d_pane_one_line_function_pinned() {
    let script = include_str!("../src/view3d/viewer.js");
    let expected = r#"const oneLine = value => String(value ?? "").replace(/[\p{Cc}\u2028\u2029\u061c\u200e\u200f\u202a-\u202e\u2066-\u2069]/gu, " ");"#;
    assert_eq!(
        script
            .lines()
            .filter(|line| line.trim() == expected)
            .count(),
        1
    );
}

#[test]
fn view3d_caption_preserves_unicode_boundaries() {
    let script = include_str!("../src/view3d/viewer.js");
    // Pin the scalar iterator and its early exit in this dependency-free test.
    let helper = r#"function shortCaption(text) {
    let count = 0;
    let prefixEnd = 0;
    for (const scalar of text) {
      count++;
      if (count > 25) return text.slice(0, prefixEnd) + "...";
      if (count <= 22) prefixEnd += scalar.length;
    }
    return text;
  }"#;
    assert_eq!(script.matches(helper).count(), 1);
}

#[test]
fn view3d_caption_uses_sanitized_label() {
    let script = include_str!("../src/view3d/viewer.js");
    let (setup, draw) = script.split_once("function draw()").unwrap();
    assert!(setup.contains(
        "const captions = nodes.map((_, i) => shortCaption(oneLine(nodes[i].label[0])));"
    ));
    assert!(draw.contains("const caption = captions[i];"));
    assert!(draw.contains("pen.strokeText(caption, x, y - 18);"));
    assert!(draw.contains("pen.fillText(caption, x, y - 18);"));
    assert!(script.contains(r#"byId("name").textContent = oneLine(node.label[0]);"#));
}

#[test]
fn view3d_keyboard_keeps_browser_shortcuts() {
    let script = include_str!("../src/view3d/viewer.js");
    // The guard must run before selection, rotation, zoom or cancellation.
    let listener = r#"canvas.addEventListener("keydown", e => {
    if (e.ctrlKey || e.metaKey || e.altKey || e.isComposing) return;
    switch (e.key) {
      case "ArrowLeft": select(selected - 1); break;
      case "ArrowRight": select(selected + 1); break;
      case "ArrowUp": yaw += 0.2; draw(); break;
      case "ArrowDown": yaw -= 0.2; draw(); break;
      case "+": magnify(1.2); break;
      case "-": magnify(1 / 1.2); break;
      default: return;
    }
    e.preventDefault();
  });"#;
    assert_eq!(script.matches(listener).count(), 1);
}

#[test]
fn view3d_wheel_keeps_modified_scroll() {
    let script = include_str!("../src/view3d/viewer.js");
    let listener = r#"canvas.addEventListener("wheel", e => {
    if (e.ctrlKey || e.metaKey || e.altKey) return;
    if (e.deltaY === 0) return;
    e.preventDefault();
    magnify(Math.exp(-e.deltaY / 500));
  }, {passive: false});"#;
    assert_eq!(script.matches(listener).count(), 1);
}

#[test]
fn view3d_wheel_leaves_horizontal_scroll_alone() {
    // Both viewer forms must return before cancelling the event or changing zoom.
    let start = r#"canvas.addEventListener("wheel", e => {
    if (e.ctrlKey || e.metaKey || e.altKey) return;
    if (e.deltaY === 0) return;
    e.preventDefault();"#;
    for report in [parsed(&sample()), project_report(&project_document())] {
        let page = html(&report, None);
        assert_eq!(page.matches(start).count(), 1);
    }
}

#[test]
fn view3d_pane_strings_use_one_line() {
    let script = include_str!("../src/view3d/viewer.js");
    for raw in [
        "${e.id}",
        "${e.label}",
        "${e.previous}",
        "${e.previousClass}",
        "${mark(e)}",
        "${mark(entry)}",
        "= node.label[0];",
        "= node.label[1];",
        "= nodes[i].label[0];",
    ] {
        assert!(!script.contains(raw), "raw display: {raw}");
    }
    for (display, count) in [
        ("oneLine(e.id)", 4),
        ("oneLine(e.label)", 1),
        ("oneLine(e.previous)", 3),
        ("oneLine(e.previousClass)", 1),
        ("oneLine(mark(e))", 2),
        ("oneLine(node.label[0])", 1),
        ("oneLine(node.label[1])", 1),
        ("oneLine(nodes[i].label[0])", 1),
    ] {
        assert_eq!(script.matches(display).count(), count, "{display}");
    }
}

#[test]
fn view3d_pane_keys_stay_raw() {
    let script = include_str!("../src/view3d/viewer.js");
    for raw in ["?.[edge.id]", ".map(e => e.id)", "e.previous !== e.label"] {
        assert!(script.contains(raw), "missing raw operation: {raw}");
    }
}

fn root(path: &str, symbol: &str, d: Value) -> Value {
    json!({"repo_path":path,"qualified_symbol":symbol,"disambiguator":d})
}

fn root_texts(data: &Value) -> Vec<&str> {
    let mut texts: Vec<_> = data["roots"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["text"].as_str().unwrap())
        .collect();
    texts.sort_unstable();
    texts
}

#[test]
fn view3d_roots_listed() {
    let mut items = sample();
    items.truncate(3);
    items[0]["slice_root"] = root("src/b.ts", "h", json!(0));
    items[1]["slice_root"] = root("src/a.ts", "registerRoutes::<anon>", json!(1));
    items[2]["slice_root"] = root("src/a.ts", "registerRoutes::<anon>", json!(0));
    let data = model(&parsed(&items), None);
    let indices: Vec<_> = data["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .filter(|(_, n)| n["kind"] == "Entrypoint")
        .map(|(i, _)| json!(i))
        .collect();
    let values: Vec<_> = data["roots"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["value"].clone())
        .collect();
    assert_eq!(values, indices);
    assert_eq!(
        root_texts(&data),
        [
            "h in src/b.ts #0",
            "registerRoutes::<anon> in src/a.ts #0",
            "registerRoutes::<anon> in src/a.ts #1"
        ]
    );
}

#[test]
fn view3d_roots_text_is_data() {
    let mut items = sample();
    items.truncate(1);
    items[0]["slice_root"] = root("p\u{85}q", "a\u{2028}b\u{202e}c\nd", json!(2));
    assert_eq!(
        root_texts(&model(&parsed(&items), None)),
        ["a b c d in p q #2"]
    );
}

#[test]
fn view3d_roots_without_disambiguator() {
    let mut items = sample();
    items.truncate(2);
    items[0]["slice_root"] = json!({"repo_path":"x","qualified_symbol":"f"});
    items[1]["slice_root"] = root("y", "g", json!("1"));
    assert_eq!(
        root_texts(&model(&parsed(&items), None)),
        ["f in x", "g in y"]
    );
}

#[test]
fn view3d_roots_include_before_only() {
    let mut items = sample();
    items.truncate(2);
    items[0]["slice_root"] = root("old.ts", "gone", json!(0));
    items[1]["slice_root"] = root("a.ts", "kept", json!(0));
    let before = parsed(&items);
    let after = parsed(&items[1..]);
    assert_eq!(
        root_texts(&model(&after, Some(&before))),
        ["gone in old.ts #0", "kept in a.ts #0"]
    );
}

#[test]
fn view3d_root_filter_controls_static() {
    let page = html(&parsed(&sample()), None);
    for marker in [
        r#"<label>Entrypoint <select id="root"></select></label>"#,
        r#"createElement("option")"#,
        "<option",
    ] {
        assert_eq!(page.matches(marker).count(), 1);
    }
    for marker in [
        r#"{value: "", text: "All entrypoints"}"#,
        "String(edge.path[0]) === rootFilter",
        "from ${rootText}",
        "Choose All checks and All entrypoints to clear the filters.",
        "Hidden obligations are not passes.",
    ] {
        assert!(page.contains(marker), "missing {marker}");
    }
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

fn project_report(doc: &Value) -> Report {
    report(&serde_json::to_vec(doc).unwrap()).unwrap()
}

#[test]
fn view3d_project_report_matches_inner() {
    let mut p = project_document();
    p["analysis"] = serde_json::from_str(include_str!(
        "../../../fixtures/ts/cp01_workspace_family/expected.json"
    ))
    .unwrap();
    let inner = project_report(&p["analysis"]);
    let outer = project_report(&p);
    assert_eq!(model(&outer, None), model(&inner, None));
    assert!(html(&outer, None).contains("Coverage: partial"));
    assert!(!html(&inner, None).contains("Coverage: partial"));
}

#[test]
fn view3d_project_syntax_sinks_unknown() {
    let mut p = syntax_document();
    p["analysis"] = project_document()["analysis"].take();
    let report = project_report(&p);
    let data = model(&report, None);
    let mut keys = std::collections::BTreeSet::new();
    for (index, node) in data["nodes"].as_array().unwrap().iter().enumerate() {
        if node["syntax"] != true {
            continue;
        }
        assert!(keys.insert(node["key"].as_str().unwrap()));
        assert_eq!(node["class"], "Unknown");
        assert_eq!(node["cause"], "UnsupportedLanguage");
        assert_eq!(node["layer"], 2);
        assert!(
            data["edges"]
                .as_array()
                .unwrap()
                .iter()
                .all(|edge| !edge["path"].as_array().unwrap().contains(&json!(index)))
        );
    }
    assert_eq!(keys.len(), 2);
    assert!(html(&report, None).contains("Coverage: partial"));
}

#[test]
fn view3d_project_no_analysis() {
    let p = syntax_document();
    let r = project_report(&p);
    assert_eq!(model(&r, None)["nodes"].as_array().unwrap().len(), 2);
    let page = html(&r, None);
    assert!(page.contains("No deep analysis ran."));
    assert!(page.contains("Syntax-only sinks: 2 | Unanalyzed sink sites: 2"));
    assert!(page.contains("Coverage: partial"));
    let script = page
        .split_once("<script>")
        .unwrap()
        .1
        .split_once("</script>")
        .unwrap()
        .0;
    assert!(page.contains(&format!("script-src 'sha256-{}'", hash(script))));
    assert!(script.contains("nodes[i].syntax ? colors.Unknown"));
    assert!(script.contains("Unknown (${oneLine(node.cause)})"));
    let mut empty = p;
    empty["syntax_sinks"] = json!([]);
    assert_eq!(
        model(&project_report(&empty), None)["nodes"][0]["kind"],
        "No data"
    );
}

#[test]
fn view3d_project_text_inert() {
    let mut p = syntax_document();
    let text = "a\r\n\u{2028}\u{202e}</script>&\"";
    let sink = &mut p["syntax_sinks"][0];
    sink["callee"] = json!(text);
    sink["at"] = json!(text);
    let page = html(&project_report(&p), None);
    let tail = page.split_once("id=\"veryn-data\">").unwrap().1;
    assert_eq!(tail.matches("</script>").count(), 1);
    let data = tail.split_once("</script>").unwrap().0;
    assert!(!data.contains(['<', '>', '&', '\r', '\n', '\u{2028}']));
    let value: Value = serde_json::from_str(data).unwrap();
    assert!(
        value["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|node| node["label"][1] == text
                && node["label"][0].as_str().unwrap().contains(text))
    );
    assert!(page.contains("oneLine(node.label[0])"));
    assert!(page.contains("oneLine(node.label[1])"));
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
fn view3d_shared_obligations_drawn_with_own_state() {
    let mut doc = shared_project();
    doc["analysis"]["obligations"] =
        json!([item("deep", json!({"Resolved":"EstablishedUnderModel"}))]);
    doc["shared"]["a.py"] = shared_file(&[item("a", json!({"Unknown":["UnsupportedResolution"]}))]);
    doc["shared"]["b.py"] = shared_file(&[item("b", json!({"Resolved":"StaticCandidate"}))]);
    let data = model(&project_report(&doc), None);
    let edges = data["edges"].as_array().unwrap();
    assert_eq!(edges.len(), 3);
    for (id, class) in [("deep", "Established"), ("a", "Unknown"), ("b", "Possible")] {
        let edge = edges.iter().find(|e| e["id"] == id).unwrap();
        assert_eq!(edge["class"], class);
        assert!(data["details"][id].is_object());
        if id == "a" {
            assert!(!edge.to_string().contains("EstablishedUnderModel"));
            assert!(
                !data["details"][id]
                    .to_string()
                    .contains("EstablishedUnderModel")
            );
        }
    }
}

#[test]
fn view3d_shared_unmatched_is_unknown_with_causes() {
    let mut doc = shared_project();
    let row = unmatched(json!(["UnsupportedResolution", "DynamicCall"]));
    doc["shared"]["a.py"]["unmatched"] = json!([row, row]);
    let r = project_report(&doc);
    let data = model(&r, None);
    let nodes = data["nodes"].as_array().unwrap();
    assert_eq!(nodes.len(), 2);
    assert_ne!(nodes[0]["key"], nodes[1]["key"]);
    for node in nodes {
        assert_eq!(node["class"], "Unknown");
        assert_eq!(node["cause"], "UnsupportedResolution, DynamicCall");
        assert_eq!(node["syntax"], true);
        assert_eq!(node["label"], json!(["python: save", "a.py:5"]));
    }
    assert_eq!(data["edges"], json!([]));
    assert!(!data.to_string().contains("UnsupportedLanguage"));
    let page = html(&r, None);
    assert!(page.contains("Coverage: partial"));
    assert!(page.contains("Shared files: 1 | Failed shared files: 0 | Unmatched shared sinks: 2"));
}

#[test]
fn view3d_shared_failure_visible_without_sinks() {
    let mut doc = shared_project();
    doc["analysis"] = Value::Null;
    for (path, failure) in [("a.py", "Compile"), ("b.py", "Panic")] {
        doc["shared"][path] =
            json!({"grammar":"python","report":null,"failure":failure,"unmatched":[]});
    }
    let r = project_report(&doc);
    let data = model(&r, None);
    let nodes = data["nodes"].as_array().unwrap();
    assert_eq!(nodes.len(), 2);
    for (path, failure, cause) in [
        ("a.py", "Compile", "UnsupportedResolution"),
        ("b.py", "Panic", "FrontendPanic"),
    ] {
        let node = nodes.iter().find(|n| n["label"][1] == path).unwrap();
        assert_eq!(
            node["label"][0],
            format!("python: analysis failed ({failure})")
        );
        assert_eq!(node["kind"], "File");
        assert_eq!(node["layer"], 2);
        assert_eq!(node["syntax"], true);
        assert_eq!(node["class"], "Unknown");
        assert_eq!(node["cause"], cause);
    }
    let page = html(&r, None);
    assert!(page.contains("Coverage: partial"));
    assert!(page.contains("Failed shared files: 2"));
    assert!(page.contains("No deep analysis ran."));
    doc["shared"]["a.py"]["unmatched"] = json!([unmatched(json!(["A"]))]);
    assert_eq!(
        model(&project_report(&doc), None)["nodes"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
}

#[test]
fn view3d_shared_header_complete_only_when_clean() {
    let clean = shared_project();
    assert!(html(&project_report(&clean), None).contains("Coverage: complete"));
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
        let page = html(&project_report(&doc), None);
        assert!(page.contains("Coverage: partial"), "{path}");
        assert!(!page.contains("No deep analysis ran."), "{path}");
    }
}

#[test]
fn view3d_shared_duplicate_id_refused() {
    let mut doc = shared_project();
    let entry = item("same", json!("Unresolved"));
    doc["shared"]["a.py"] = shared_file(std::slice::from_ref(&entry));
    for path in ["/analysis", "/shared/b.py"] {
        let mut duplicate = doc.clone();
        if path == "/analysis" {
            duplicate["analysis"]["obligations"] = json!([entry]);
        } else {
            duplicate["shared"]["b.py"] = doc["shared"]["a.py"].clone();
        }
        let err = report(&serde_json::to_vec(&duplicate).unwrap())
            .err()
            .unwrap();
        assert!(err.contains("duplicate obligation id"));
    }
}

#[test]
fn view3d_shared_malformed_refused() {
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
        let err = report(&serde_json::to_vec(&doc).unwrap()).err().unwrap();
        assert!(err.contains("invalid shared route report"), "{path}: {err}");
        assert_eq!(err.lines().count(), 1);
    }
}

#[test]
fn view3d_shared_before_after() {
    let mut before = shared_project();
    before["shared"]["a.py"] =
        shared_file(&[item("same", json!({"Resolved":"EstablishedUnderModel"}))]);
    before["shared"]["a.py"]["unmatched"] = json!([unmatched(json!(["Old"]))]);
    let mut after = before.clone();
    after["shared"]["a.py"]["unmatched"] = json!([unmatched(json!(["New"]))]);
    after["shared"]["a.py"]["report"]["obligations"][0]["state"] =
        json!({"Unknown":["DynamicCall"]});
    let data = model(&project_report(&after), Some(&project_report(&before)));
    let nodes: Vec<_> = data["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| n["syntax"] == true)
        .collect();
    assert_eq!(nodes.len(), 2);
    for (cause, old) in [("Old", true), ("New", false)] {
        let node = nodes.iter().find(|n| n["cause"] == cause).unwrap();
        assert_eq!(node["inBefore"], old);
        assert_eq!(node["inAfter"], !old);
    }
    assert_eq!(data["edges"][0]["change"], "lost");
    assert_eq!(data["edges"][0]["class"], "Unknown");
}

#[test]
fn view3d_shared_text_inert() {
    let text = "a\r\n\u{2028}\u{202e}</script>&\"";
    let mut doc = shared_project();
    doc["shared"] = json!({(text):{"grammar":text,"report":null,"failure":"Panic",
        "unmatched":[{"language":text,"callee":text,"at":text,"causes":[text]}]}});
    let page = html(&project_report(&doc), None);
    let tail = page.split_once("id=\"veryn-data\">").unwrap().1;
    assert_eq!(tail.matches("</script>").count(), 1);
    let data = tail.split_once("</script>").unwrap().0;
    assert!(!data.contains(['<', '>', '&', '\r', '\n', '\u{2028}']));
    let model: Value = serde_json::from_str(data).unwrap();
    assert!(
        model["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["cause"] == text)
    );
    assert!(page.contains("oneLine(node.cause)"));
}

#[test]
fn view3d_project_complete_requires_deep_clean() {
    let clean = project_document();
    assert!(html(&project_report(&clean), None).contains("Coverage: complete"));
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
        assert!(
            html(&project_report(&p), None).contains("Coverage: partial"),
            "{path}"
        );
    }
}

fn sliced_diff(entries: Value) -> Result<veryn_render::view3d::Diff, String> {
    let doc = json!({"schema":"veryn.diff/0","comparable":true,"complete":true,
        "policy_changed":false,"entries":entries});
    veryn_render::view3d::diff(doc.to_string().as_bytes())
}

fn with_slice(slice: Value) -> Value {
    json!({"state":"Unknown","slice":slice})
}

fn unplaced(entries: Value) -> Value {
    let diff = sliced_diff(entries).unwrap();
    veryn_render::view3d::model_with_diff(&parsed(&[]), None, Some(&diff))["unplaced"].take()
}

#[test]
fn view3d_unplaced_root_from_head() {
    let base = with_slice(root("src/a.ts", "baseHandler", json!(0)));
    let head = with_slice(root("src/b.ts", "headHandler", json!(0)));
    let rows = unplaced(json!([{"id":"x","class":"lost","base":base,"head":head}]));
    assert_eq!(
        rows[0]["root"],
        json!({"side":"head","text":"headHandler in src/b.ts #0"})
    );
    assert!(!rows.to_string().contains("baseHandler"));
}

#[test]
fn view3d_unplaced_root_from_base_when_head_null() {
    let base = with_slice(root("src/c.ts", "removedHandler", json!(2)));
    let rows = unplaced(json!([{"id":"x","class":"removed","base":base,"head":null}]));
    assert_eq!(
        rows[0]["root"],
        json!({"side":"base","text":"removedHandler in src/c.ts #2"})
    );
}

#[test]
fn view3d_unplaced_root_absent_not_borrowed() {
    let base = with_slice(root("src/a.ts", "baseHandler", json!(0)));
    let rows = unplaced(json!([
        {"id":"a","class":"lost","base":base,"head":with_slice(Value::Null)},
        {"id":"b","class":"gained","base":{"state":"Unknown"},"head":{"state":"EstablishedUnderModel"}}
    ]));
    assert_eq!(
        rows,
        json!([{"id":"a","class":"lost","attention":true},
        {"id":"b","class":"gained","attention":false}])
    );
}

#[test]
fn view3d_unplaced_root_rejects_malformed_slice() {
    for bad in [
        json!("src/a.ts"),
        json!({"repo_path":"a","qualified_symbol":"b"}),
        json!({"repo_path":"a","qualified_symbol":"b","disambiguator":1,"other":true}),
        json!({"repo_path":1,"qualified_symbol":"b","disambiguator":0}),
        json!({"repo_path":"a","qualified_symbol":false,"disambiguator":0}),
        root("a", "b", json!(-1)),
        root("a", "b", json!(1.5)),
        root("a", "b", json!(4294967296_u64)),
    ] {
        let result = sliced_diff(json!([{"id":"x","class":"lost","head":with_slice(bad.clone())}]));
        assert!(
            matches!(result,Err(e) if e.starts_with("invalid slice")),
            "{bad}"
        );
    }
    let head = with_slice(root("a", "b", json!(u32::MAX)));
    let result =
        sliced_diff(json!([{"id":"x","class":"gained","base":with_slice(json!(7)),"head":head}]));
    assert!(matches!(result,Err(e) if e.starts_with("invalid slice")));
    assert!(sliced_diff(json!([{"id":"x","class":"gained","head":head}])).is_ok());
}

#[test]
fn view3d_unplaced_root_text_is_line_safe() {
    let head = with_slice(root("src/\nx.ts", "sym\u{202e}\u{2028}x", json!(0)));
    let rows = unplaced(json!([{"id":"x","class":"lost","head":head}]));
    assert_eq!(
        rows[0]["root"],
        json!({"side":"head","text":"sym  x in src/ x.ts #0"})
    );
}

#[test]
fn view3d_unplaced_root_placed_entries_unchanged() {
    let after = parsed(&[item("x", json!("Unresolved"))]);
    let render = |side: Value| {
        let diff = sliced_diff(json!([{"id":"x","class":"lost","base":side,"head":side}])).unwrap();
        veryn_render::view3d::model_with_diff(&after, None, Some(&diff))
    };
    let plain = render(json!({"state":"Unknown"}));
    let data = render(with_slice(root("a", "b", json!(0))));
    assert_eq!(data["edges"], plain["edges"]);
    assert_eq!(data["edges"][0]["diff"], "lost");
    assert_eq!(data["edges"][0]["attention"], true);
    assert!(
        data["edges"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e.get("root").is_none())
    );
    assert_eq!(data["unplaced"], json!([]));
}

#[test]
fn view3d_unplaced_root_viewer_text() {
    for report in [parsed(&sample()), project_report(&project_document())] {
        let page = html(&report, None);
        let script = page
            .split_once("<script>")
            .unwrap()
            .1
            .split_once("</script>")
            .unwrap()
            .0;
        assert!(script.lines().any(|line|line.trim()==r#"const rootLine = e => e.root ? `entrypoint (${e.root.side}): ${oneLine(e.root.text)}` : "entrypoint: not recorded";"#));
        assert!(script.lines().any(|line|line.trim()==r#"byId("unplaced").textContent = unplaced.map(e => `${oneLine(e.id)}\n${oneLine(mark(e))}\n${rootLine(e)}`).join("\n\n");"#));
        assert!(page.contains(&format!("script-src 'sha256-{}'", hash(script))));
    }
}

fn has_keyboard_help(page: &str) -> bool {
    let canvas =
        r#"<canvas tabindex="0" aria-label="Obligation paths" aria-describedby="help"></canvas>"#;
    let help = r#"<p id="help">Drag to rotate or scroll to zoom. With the map focused, use Left and Right to select a node, Up and Down to rotate, and + or - to zoom.</p>"#;
    page.matches(r#"id="help""#).count() == 1
        && page.matches("<canvas").count() == 1
        && page.contains(canvas)
        && page.contains(help)
}

#[test]
fn view3d_help_names_keyboard_actions() {
    let after = parsed(&sample());
    let before = parsed(&sample()[..2]);
    for page in [html(&after, None), html(&after, Some(&before))] {
        assert!(has_keyboard_help(&page));
    }
}

#[test]
fn view3d_help_rejects_drift() {
    let page = html(&parsed(&sample()), None);
    assert!(has_keyboard_help(&page));
    for (original, changed) in [
        (
            "Left and Right to select a node, Up and Down to rotate",
            "Up and Down to select a node, Left and Right to rotate",
        ),
        ("+ or - to zoom", "+ to zoom"),
        (
            r#"aria-describedby="help""#,
            r#"aria-describedby="missing""#,
        ),
        (r#"<p id="help">"#, r#"<p id="help"></p><p id="help">"#),
    ] {
        assert!(!has_keyboard_help(&page.replacen(original, changed, 1)));
    }
}

fn node_labels_agree(page: &str) -> bool {
    let Some((_, aside)) = page.split_once("<aside>") else {
        return false;
    };
    let Some((aside, _)) = aside.split_once("</aside>") else {
        return false;
    };
    let Some((_, previous)) = aside.split_once(r#"<button id="prev" "#) else {
        return false;
    };
    let Some((attributes, content)) = previous.split_once('>') else {
        return false;
    };
    page.matches(r#"id="prev""#).count() == 1
        && page.matches(r#"id="next""#).count() == 1
        && attributes == r#"aria-label="Previous node""#
        && content.starts_with("Previous node</button>")
        && content.contains(r#"<button id="next">Next node</button>"#)
}

#[test]
fn view3d_node_labels_agree() {
    let after = parsed(&sample());
    let before = parsed(&sample()[..2]);
    for page in [html(&after, None), html(&after, Some(&before))] {
        assert!(node_labels_agree(&page));
    }
}

#[test]
fn view3d_node_labels_reject_drift() {
    let page = html(&parsed(&sample()), None);
    assert!(node_labels_agree(&page));
    let previous = r#"<button id="prev" aria-label="Previous node">Previous node</button>"#;
    let swapped = page
        .replacen(r#"id="prev""#, r#"id="temp""#, 1)
        .replacen(r#"id="next""#, r#"id="prev""#, 1)
        .replacen(r#"id="temp""#, r#"id="next""#, 1);
    for (case, changed) in [
        (
            "old visible label",
            page.replacen(">Previous node<", ">Back<", 1),
        ),
        (
            "wrong accessible name",
            page.replacen(r#"aria-label="Previous node""#, r#"aria-label="Back""#, 1),
        ),
        ("swapped IDs", swapped),
        (
            "duplicate previous",
            page.replacen(previous, &previous.repeat(2), 1),
        ),
        (
            "label outside button",
            page.replacen(
                ">Previous node</button>",
                "></button><span>Previous node</span>",
                1,
            ),
        ),
    ] {
        assert!(!node_labels_agree(&changed), "{case}");
    }
}

#[test]
fn map_csp_hashes_match_inline_bytes() {
    let page = veryn_render::map::html(&bytes(&sample())).unwrap();
    for (tag, directive) in [("script", "script"), ("style", "style")] {
        let body = page
            .split_once(&format!("<{tag}>"))
            .unwrap()
            .1
            .split_once(&format!("</{tag}>"))
            .unwrap()
            .0;
        assert!(page.contains(&format!("{directive}-src 'sha256-{}'", hash(body))));
    }
}

#[test]
fn simple_map_csp_hash_matches_its_own_script() {
    let report = br#"{"schema":"veryn.dossier/0","graph":{"nodes":[],"edges":[]}}"#;
    let page = veryn_render::map::simple(report).unwrap();
    let script = page
        .split_once("<script>")
        .unwrap()
        .1
        .split_once("</script>")
        .unwrap()
        .0;
    assert_eq!(script, include_str!("../src/map/graph/simple.js"));
    assert!(page.contains(&format!("script-src 'sha256-{}'", hash(script))));
}

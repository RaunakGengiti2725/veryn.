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

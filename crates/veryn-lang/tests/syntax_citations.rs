use std::collections::BTreeMap;

const GUIDE: &str = include_str!("../../../docs/wave1-syntax.md");
const SOURCES: [(&str, &str); 5] = [
    ("csharp", include_str!("wave1_csharp.rs")),
    ("go", include_str!("wave1_go.rs")),
    ("java", include_str!("wave1_java.rs")),
    ("php", include_str!("wave1_php.rs")),
    ("ruby", include_str!("wave1_ruby.rs")),
];

type Check<T> = Result<T, &'static str>;

// The guide uses single backticks and simple inline links.
fn cells(row: &str) -> Check<[&str; 4]> {
    let row = row
        .strip_prefix('|')
        .and_then(|s| s.strip_suffix('|'))
        .ok_or("row")?;
    let mut code = false;
    let fields: Vec<_> = row
        .split(|c| {
            if c == '`' {
                code = !code;
            }
            c == '|' && !code
        })
        .map(str::trim)
        .collect();
    if code {
        return Err("code span");
    }
    fields.try_into().map_err(|_| "columns")
}

fn link(text: &str) -> Check<(&str, &str)> {
    let (label, path) = text
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(')'))
        .and_then(|s| s.split_once("]("))
        .ok_or("link")?;
    if label.is_empty() || label.contains(['[', ']']) || path.contains(['(', ')']) {
        return Err("link");
    }
    Ok((label, path))
}

// Look only for adjacent, unindented test attributes and declarations.
// Skip comments and string bodies, including multiline Rust examples.
fn declared(src: &str, name: &str) -> bool {
    let signature = format!("fn {name}() {{");
    let mut attribute = false;
    let mut depth = 0;
    let mut quote: Option<String> = None;
    for line in src.lines() {
        let outside = depth == 0 && quote.is_none();
        if outside && attribute && line == signature {
            return true;
        }
        attribute = outside && line == "#[test]";
        let mut rest = line;
        while !rest.is_empty() {
            if let Some(end) = &quote {
                if let Some(tail) = rest.strip_prefix(end) {
                    rest = tail;
                    quote = None;
                    continue;
                }
                if end == "\"" && rest.starts_with('\\') {
                    rest = &rest[1..];
                }
            } else if rest.starts_with("/*") {
                depth += 1;
                rest = &rest[2..];
                continue;
            } else if depth > 0 {
                if let Some(tail) = rest.strip_prefix("*/") {
                    depth -= 1;
                    rest = tail;
                    continue;
                }
            } else if rest.starts_with("//") {
                break;
            } else if let Some(tail) = rest.strip_prefix('r') {
                let hashes = tail.len() - tail.trim_start_matches('#').len();
                if let Some(body) = tail[hashes..].strip_prefix('"') {
                    quote = Some(format!("\"{}", "#".repeat(hashes)));
                    rest = body;
                    continue;
                }
            } else if rest.starts_with('"') {
                quote = Some("\"".into());
            }
            let mut chars = rest.chars();
            chars.next();
            rest = chars.as_str();
        }
    }
    false
}

fn check(doc: &str, sources: &[(&str, &str)]) -> Check<()> {
    let mut remaining: BTreeMap<_, _> = sources.iter().copied().collect();
    let mut headers = doc.lines().filter(|l| l.starts_with("| Grammar ID |"));
    let header = headers.next().ok_or("header")?;
    if headers.next().is_some() || cells(header)?[3] != "Source" {
        return Err("header");
    }
    let mut lines = doc.lines().skip_while(|line| *line != header).skip(1);
    if cells(lines.next().ok_or("separator")?)? != ["---"; 4] {
        return Err("separator");
    }
    for row in lines.take_while(|line| !line.trim().is_empty()) {
        let [key, _, _, source] = cells(row)?;
        let id = key
            .strip_prefix('`')
            .and_then(|s| s.strip_suffix('`'))
            .ok_or("id")?;
        let src = remaining.remove(id).ok_or("duplicate or unknown")?;
        let (tests, adapter) = source.split_once(" · ").ok_or("links")?;
        let (label, test_path) = link(tests)?;
        let (_, adapter_path) = link(adapter)?;
        let root = "../crates/veryn-lang";
        let destinations = test_path == format!("{root}/tests/wave1_{id}.rs")
            && adapter_path == format!("{root}/src/shared/adapters/{id}.rs");
        if !destinations {
            return Err("destination");
        }
        let names = [
            format!("{id}_guard_walk_pins"),
            format!("{id}_rejected_families_unsupported"),
        ];
        let expected = names.join(" and ");
        if label != expected {
            return Err("label");
        }
        if !names.iter().all(|name| declared(src, name)) {
            return Err("declaration");
        }
    }
    if !remaining.is_empty() {
        return Err("missing");
    }
    Ok(())
}

#[test]
fn syntax_citations_match_sources() {
    assert_eq!(check(GUIDE, &SOURCES), Ok(()));
}

#[test]
fn syntax_citations_accept_reordering() {
    let rows: Vec<_> = GUIDE.lines().filter(|l| l.starts_with("| `")).collect();
    let reversed = rows.iter().rev().copied().collect::<Vec<_>>().join("\n");
    assert_ne!(reversed, rows.join("\n"));
    let first = cells(rows[0]).unwrap();
    let changed = GUIDE.replace(&rows.join("\n"), &reversed).replacen(
        rows[0],
        &format!("| {} | `x | y` | Revised prose | {} |", first[0], first[3]),
        1,
    );
    assert!(changed.contains("`x | y` | Revised prose"));
    assert_ne!(changed, GUIDE);
    assert_eq!(check(&changed, &SOURCES), Ok(()));
}

#[test]
fn syntax_citations_reject_drift() {
    let row = |key: &str| GUIDE.lines().find(|l| l.starts_with(key)).unwrap();
    let go = row("| `go`");
    let java = row("| `java`");
    let swap = |a: &str, b: &str| {
        GUIDE
            .replace(a, "@SWAP@")
            .replace(b, a)
            .replace("@SWAP@", b)
    };
    for (changed, reason) in [
        (GUIDE.replace(&format!("{go}\n"), ""), "missing"),
        (
            GUIDE.replace(go, &format!("{go}\n{go}")),
            "duplicate or unknown",
        ),
        (swap("adapters/go.rs", "adapters/java.rs"), "destination"),
        (
            swap(cells(go).unwrap()[3], cells(java).unwrap()[3]),
            "destination",
        ),
        (
            GUIDE.replace("go_guard_walk_pins", "go_guard_walk"),
            "label",
        ),
        (
            GUIDE.replace(
                "go_rejected_families_unsupported",
                "go_rejected_families_unsupported_more",
            ),
            "label",
        ),
        (GUIDE.replace("wave1_go.rs", "wave1_java.rs"), "destination"),
        (
            GUIDE.replace("go_guard_walk_pins", "go_adapter_validates"),
            "label",
        ),
    ] {
        assert_ne!(changed, GUIDE);
        assert_eq!(check(&changed, &SOURCES), Err(reason), "{reason}");
    }
    let sig = "#[test]\nfn go_guard_walk_pins() {";
    for replacement in [
        format!("/*\n{sig}\n*/"),
        format!("r#\"\n{sig}\n\"#"),
        sig.replace("pins", "pins_more"),
    ] {
        let mut sources = SOURCES;
        let (_, src) = sources.iter_mut().find(|(id, _)| *id == "go").unwrap();
        let changed = src.replace(sig, &replacement);
        assert_ne!(changed, *src);
        *src = &changed;
        assert_eq!(check(GUIDE, &sources), Err("declaration"));
    }
}

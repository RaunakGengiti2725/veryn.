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

// Only standalone comments and fences in the guide's top-level layout.
fn require_visible_header(doc: &str, header: &str) -> Check<()> {
    let mut comment = false;
    let mut fence = None;
    for line in doc.lines().take_while(|line| *line != header) {
        if comment {
            comment = !line.contains("-->");
            continue;
        }
        let body = line.trim_start_matches(' ');
        if line.len() - body.len() > 3 {
            continue;
        }
        if fence.is_none() && body.starts_with("<!--") {
            comment = !body.contains("-->");
            continue;
        }
        let Some(ch @ ('`' | '~')) = body.chars().next() else {
            continue;
        };
        let suffix = body.trim_start_matches(ch);
        let width = body.len() - suffix.len();
        if let Some((marker, minimum)) = fence {
            if ch == marker && width >= minimum && suffix.trim_matches([' ', '\t']).is_empty() {
                fence = None;
            }
        } else if width >= 3 && (ch == '~' || !suffix.contains('`')) {
            fence = Some((ch, width));
        }
    }
    if comment || fence.is_some() {
        return Err("hidden table");
    }
    Ok(())
}

fn check(doc: &str, sources: &[(&str, &str)]) -> Check<()> {
    let mut remaining: BTreeMap<_, _> = sources.iter().copied().collect();
    let mut headers = doc.lines().filter(|l| l.starts_with("| Grammar ID |"));
    let header = headers.next().ok_or("header")?;
    if headers.next().is_some() || cells(header)?[3] != "Source" {
        return Err("header");
    }
    require_visible_header(doc, header)?;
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
        let (adapter_label, adapter_path) = link(adapter)?;
        let root = "../crates/veryn-lang";
        let destinations = test_path == format!("{root}/tests/wave1_{id}.rs")
            && adapter_path == format!("{root}/src/shared/adapters/{id}.rs");
        if !destinations {
            return Err("destination");
        }
        let expected_adapter = match id {
            "csharp" => "C# adapter",
            "go" => "Go adapter",
            "java" => "Java adapter",
            "php" => "PHP adapter",
            "ruby" => "Ruby adapter",
            _ => return Err("unknown adapter"),
        };
        if adapter_label != expected_adapter {
            return Err("adapter label");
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
    let guide = GUIDE.replace("\r\n", "\n");
    let guide = guide.as_str();
    let rows: Vec<_> = guide.lines().filter(|l| l.starts_with("| `")).collect();
    let reversed = rows.iter().rev().copied().collect::<Vec<_>>().join("\n");
    assert_ne!(reversed, rows.join("\n"));
    let first = cells(rows[0]).unwrap();
    let reordered = guide.replace(&rows.join("\n"), &reversed);
    assert_ne!(reordered, guide);
    assert!(reordered.contains(&reversed));
    let changed = reordered.replacen(
        rows[0],
        &format!("| {} | `x | y` | Revised prose | {} |", first[0], first[3]),
        1,
    );
    assert!(changed.contains("`x | y` | Revised prose"));
    assert_ne!(changed, guide);
    assert_eq!(check(&changed, &SOURCES), Ok(()));
}

#[test]
fn syntax_citations_reject_drift() {
    let guide = GUIDE.replace("\r\n", "\n");
    let guide = guide.as_str();
    let row = |key: &str| guide.lines().find(|l| l.starts_with(key)).unwrap();
    let go = row("| `go`");
    let java = row("| `java`");
    let swap = |a: &str, b: &str| {
        guide
            .replace(a, "@SWAP@")
            .replace(b, a)
            .replace("@SWAP@", b)
    };
    for (changed, reason) in [
        (guide.replace(&format!("{go}\n"), ""), "missing"),
        (
            guide.replace(go, &format!("{go}\n{go}")),
            "duplicate or unknown",
        ),
        (swap("adapters/go.rs", "adapters/java.rs"), "destination"),
        (
            swap(cells(go).unwrap()[3], cells(java).unwrap()[3]),
            "destination",
        ),
        (
            guide.replace("go_guard_walk_pins", "go_guard_walk"),
            "label",
        ),
        (
            guide.replace(
                "go_rejected_families_unsupported",
                "go_rejected_families_unsupported_more",
            ),
            "label",
        ),
        (guide.replace("wave1_go.rs", "wave1_java.rs"), "destination"),
        (
            guide.replace("go_guard_walk_pins", "go_adapter_validates"),
            "label",
        ),
    ] {
        assert_ne!(changed, guide);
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
        let original = src.replace("\r\n", "\n");
        let changed = original.replace(sig, &replacement);
        assert_ne!(changed, original);
        *src = &changed;
        assert_eq!(check(GUIDE, &sources), Err("declaration"));
    }
}

#[test]
fn syntax_citations_reject_crossed_adapter_labels() {
    let labels = [
        "C# adapter",
        "Go adapter",
        "Java adapter",
        "PHP adapter",
        "Ruby adapter",
    ];
    for (i, a) in labels.iter().enumerate() {
        for b in &labels[i + 1..] {
            let changed = GUIDE
                .replace(a, "@SWAP@")
                .replace(b, a)
                .replace("@SWAP@", b);
            assert_ne!(changed, GUIDE);
            assert_eq!(
                check(&changed, &SOURCES),
                Err("adapter label"),
                "{a} and {b}"
            );
        }
    }
    for label in ["go adapter", "Go adapter extra", "Go"] {
        let changed = GUIDE.replace("Go adapter", label);
        assert_ne!(changed, GUIDE);
        assert_eq!(check(&changed, &SOURCES), Err("adapter label"), "{label}");
    }
}

#[test]
fn syntax_citations_require_visible_table() {
    let guide = GUIDE.replace("\r\n", "\n");
    let guide = guide.as_str();
    let start = guide.find("| Grammar ID |").unwrap();
    let tail = &guide[start..];
    let table = tail
        .split_once("\n\n")
        .map_or(tail, |(rows, _)| rows)
        .trim_end();
    assert_eq!(table.lines().count(), SOURCES.len() + 2);
    assert_eq!(check(&guide.replace('\n', "\r\n"), &SOURCES), Ok(()));
    for (open, close) in [
        ("<!--", "-->"),
        ("```", "```"),
        ("~~~", "~~~"),
        ("````\n```", "````"),
        ("~~~~\n~~~", "~~~~"),
    ] {
        for prefix in ["", " ", "  ", "   "] {
            let begin = format!("{prefix}{}", open.replace('\n', &format!("\n{prefix}")));
            for gap in ["\n\n", "\n"] {
                let hidden = guide.replace(table, &format!("{begin}\n{table}{gap}{prefix}{close}"));
                let closed =
                    guide.replace(table, &format!("{begin}{gap}{prefix}{close}\n\n{table}"));
                for doc in [&hidden, &hidden.replace('\n', "\r\n")] {
                    assert_eq!(check(doc, &SOURCES), Err("hidden table"), "{begin:?}");
                }
                assert_eq!(check(&closed, &SOURCES), Ok(()));
            }
        }
    }
}

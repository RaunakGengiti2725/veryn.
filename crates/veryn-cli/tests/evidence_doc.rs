use std::fs;
use std::path::Path;

const ROWS: [&str; 13] = [
    "Adversarial fixtures: alternate-branch join, reassignment invalidation, wrong row, explicit unknowns.",
    "Cross-language conformance matrix.",
    "Determinism across worker counts and input orders.",
    "Identity stability under unrelated edits.",
    "Unknown rate and depth measurements on synthetic fixtures.",
    "Unknown rate on real handler code.",
    "Cold throughput baseline.",
    "Documented IR version, summary version and report schema.",
    "Module resolution over an immutable snapshot.",
    "Function summaries agree with inlining.",
    "Per-version summary goldens for recursive functions.",
    "VerynBench methodology and harnesses.",
    "First published VerynBench results.",
];

fn doc() -> String {
    fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/evidence.md"
    ))
    .unwrap()
}

fn spans(text: &str) -> impl Iterator<Item = &str> {
    text.lines().flat_map(|line| {
        assert_eq!(
            line.matches('`').count() % 2,
            0,
            "unpaired backtick: {line}"
        );
        line.split('`').skip(1).step_by(2).inspect(|span| {
            assert!(
                !span.starts_with('/') && !span.contains('*') && !span.contains(".."),
                "invalid span: {span}"
            );
        })
    })
}

fn is_path(span: &&str) -> bool {
    *span == "README.md"
        || ["crates/", "fixtures/", "docs/", "benchmarks/"]
            .iter()
            .any(|prefix| span.starts_with(prefix))
}

fn is_command(span: &&str) -> bool {
    span.starts_with("cargo test ") || span.starts_with("cargo bench ")
}

#[test]
fn evidence_doc_paths_exist() {
    let doc = doc();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let paths: Vec<_> = spans(&doc).filter(is_path).collect();
    assert!(paths.len() >= 34, "too few paths: {}", paths.len());
    let missing: Vec<_> = paths
        .into_iter()
        .filter(|name| {
            let path = root.join(name);
            !(path.is_file() || path.is_dir() && fs::read_dir(path).unwrap().next().is_some())
        })
        .collect();
    assert!(missing.is_empty(), "missing or empty paths: {missing:?}");
}

fn has_name(manifest: &str, section: &str, name: &str) -> bool {
    let expected = format!("name = \"{name}\"");
    let mut active = false;
    for line in manifest.lines().map(str::trim) {
        if line.starts_with('[') {
            active = line == section;
        } else if active && line == expected {
            return true;
        }
    }
    false
}

#[test]
fn evidence_doc_commands_name_real_targets() {
    let doc = doc();
    let commands: Vec<_> = spans(&doc).filter(is_command).collect();
    assert!(commands.len() >= 23, "too few commands: {}", commands.len());
    for cmd in commands {
        let args: Vec<_> = cmd.split(' ').collect();
        let (package, target, bench) = match args.as_slice() {
            ["cargo", "test", "-p", package, "--test", target] => (*package, *target, false),
            ["cargo", "bench", "-p", package, "--bench", target] => (*package, *target, true),
            _ => panic!("invalid command: {cmd}"),
        };
        for name in [package, target] {
            assert!(
                !name.is_empty()
                    && name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')),
                "{cmd}"
            );
        }
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join(package);
        let manifest =
            fs::read_to_string(dir.join("Cargo.toml")).unwrap_or_else(|err| panic!("{cmd}: {err}"));
        assert!(has_name(&manifest, "[package]", package), "{cmd}");
        if bench {
            assert!(
                dir.join(format!("benches/{target}.rs")).is_file()
                    && has_name(&manifest, "[[bench]]", target),
                "{cmd}"
            );
        } else {
            assert!(
                dir.join(format!("tests/{target}.rs")).is_file()
                    || dir.join(format!("tests/{target}/main.rs")).is_file(),
                "{cmd}"
            );
        }
    }
}

fn evidence_rows(doc: &str) -> Option<Vec<[&str; 4]>> {
    let rows = doc
        .lines()
        .map(str::trim)
        .enumerate()
        .filter(|(_, line)| line.starts_with('|'))
        .collect::<Vec<_>>();
    if rows.windows(2).any(|w| w[0].0 + 1 != w[1].0) {
        return None;
    }
    let mut table = rows.into_iter().map(|(_, line)| line);
    if table.next()? != "| Evidence | Status | Where | Reproduce |"
        || table.next()? != "| --- | --- | --- | --- |"
    {
        return None;
    }
    table
        .map(|line| {
            line.strip_prefix('|')?
                .strip_suffix('|')?
                .split('|')
                .map(str::trim)
                .collect::<Vec<_>>()
                .try_into()
                .ok()
        })
        .collect()
}

#[test]
fn evidence_table_rejects_extra_columns() {
    let text = doc().replace("\r\n", "\n");
    for newline in ["\n", "\r\n"] {
        let doc = text.replace('\n', newline);
        assert!(evidence_rows(&doc).is_some());
        for line in text.lines().filter(|s| s.starts_with('|')).skip(1) {
            for gap in ["", "plain prose"] {
                let split = doc.replacen(line, &format!("{gap}{newline}{line}"), 1);
                assert!(evidence_rows(&split).is_none(), "gap before {line}");
            }
        }
        for line in text.lines().filter(|s| s.starts_with('|')).take(3) {
            assert!(
                evidence_rows(&doc.replacen(line, &format!("{line}|"), 1)).is_none(),
                "{line}"
            );
        }
    }
}

#[test]
fn evidence_doc_rows_are_complete() {
    let doc = doc();
    assert_eq!(doc.lines().next(), Some("# Phase A evidence index"));
    assert!(doc.contains("This page is an index, not a verdict. It says where each piece of evidence lives and how to reproduce it; read the source or run the command to judge it."));
    let mut names = Vec::new();
    for cells @ [name, status, location, reproduce] in
        evidence_rows(&doc).expect("four-column evidence table")
    {
        names.push(name);
        match status {
            "in repository" => {
                assert!(spans(location).any(|s| is_path(&s)), "missing path: {name}");
                assert!(
                    spans(reproduce).any(|s| is_command(&s)),
                    "missing command: {name}"
                );
            }
            "pending" => {
                assert!(
                    !location.is_empty() && cells.iter().all(|cell| !cell.contains('`')),
                    "invalid pending row: {name}"
                );
                assert_eq!(reproduce, "-", "{name}");
            }
            _ => panic!("invalid status: {cells:?}"),
        }
    }
    assert_eq!(names, ROWS);
}

#[test]
fn evidence_doc_makes_no_verdict_or_private_claims() {
    let doc = doc();
    for marker in [
        concat!("/Use", "rs/"),
        concat!("IMPLEMENTATION", "_PLAN"),
        concat!("handoffs", "/"),
        concat!("CLAUDE", ".md"),
    ] {
        assert!(!doc.contains(marker), "private reference: {marker}");
    }
    for word in doc.split(|c: char| !c.is_alphanumeric() && c != '_') {
        let decision = word
            .strip_prefix('D')
            .is_some_and(|s| s.bytes().take_while(u8::is_ascii_digit).count() >= 3);
        assert!(
            !decision && !matches!(word.as_bytes(), [b'F', b'1'..=b'7']),
            "private label: {word}"
        );
        assert!(
            !matches!(
                word.to_ascii_lowercase().as_str(),
                "green" | "passes" | "passed" | "met" | "satisfied"
            ),
            "verdict word: {word}"
        );
    }
}

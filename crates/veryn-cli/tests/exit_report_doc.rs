use std::fs;
use std::path::Path;

const HEADINGS: [&str; 15] = [
    "## Exit fixtures",
    "## Join and closure semantics",
    "## No unsound proof from modeled constructs",
    "## Determinism",
    "## Identity stability",
    "## Unknown rate on real handlers",
    "## Language-neutral IR",
    "## Summaries agree with inlining",
    "## Evidence before Phase B",
    "## Launch bar",
    "### Install",
    "### First result on your own repository",
    "### Compare two runs",
    "### In the agent loop",
    "### Demo on the front page",
];

fn doc() -> String {
    fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/phase-a-exit.md"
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

fn paths(text: &str) -> impl Iterator<Item = &str> {
    spans(text).filter(|span| {
        *span == "README.md"
            || ["crates/", "fixtures/", "docs/", "benchmarks/"]
                .iter()
                .any(|prefix| span.starts_with(prefix))
    })
}

fn exists(span: &str) -> bool {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(span);
    path.is_file() || (path.is_dir() && path.read_dir().unwrap().next().is_some())
}

#[test]
fn exit_report_has_every_section() {
    let doc = doc();
    assert_eq!(doc.lines().next(), Some("# Phase A exit report"));
    let headings: Vec<_> = doc.lines().filter(|line| line.starts_with("##")).collect();
    assert_eq!(headings, HEADINGS);
}

#[test]
fn exit_report_sections_have_three_labels() {
    let doc = doc();
    for heading in HEADINGS {
        if matches!(heading, "## Evidence before Phase B" | "## Launch bar") {
            continue;
        }
        let mut lines = doc.lines().skip_while(|line| *line != heading);
        assert_eq!(lines.next(), Some(heading));
        let body = lines.take_while(|line| !line.starts_with("##"));
        for label in ["What would show it fails:", "Evidence:", "Result:"] {
            let mut values = body.clone().filter_map(|line| line.strip_prefix(label));
            let value = values.next().unwrap_or_default().trim();
            assert!(
                !value.is_empty() && values.next().is_none(),
                "{heading}: {label}"
            );
            if label == "Evidence:" {
                assert!(
                    paths(value).any(exists) || value.contains("](evidence.md)"),
                    "{heading}"
                );
            }
        }
    }
}

#[test]
fn exit_report_pending_markers_name_their_section() {
    let mut marker = String::new();
    for line in doc().lines() {
        if line.starts_with("##") {
            let slug = line
                .to_lowercase()
                .split(|c: char| !c.is_alphanumeric())
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join("-");
            marker = format!("PENDING({slug})");
        }
        for (offset, _) in line.match_indices("PENDING(") {
            assert!(
                !marker.is_empty() && line[offset..].starts_with(&marker),
                "{line}"
            );
        }
        if let Some(result) = line.strip_prefix("Result:") {
            let result = result.trim();
            if result.contains("PENDING(") {
                let description = result
                    .strip_prefix(&marker)
                    .and_then(|s| s.strip_prefix(": "))
                    .unwrap_or_default();
                assert!(
                    !description.trim().is_empty()
                        && !description.contains("PENDING(")
                        && !result.contains(char::is_numeric),
                    "{line}"
                );
            } else {
                let command = spans(result).any(|span| {
                    matches!(
                        span.split_whitespace()
                            .take(2)
                            .collect::<Vec<_>>()
                            .as_slice(),
                        ["cargo", "test" | "bench"]
                    )
                });
                assert!(
                    command || paths(result).any(exists),
                    "missing source: {line}"
                );
            }
        }
    }
}

#[test]
fn exit_report_phase_b_bullets_name_evidence() {
    let doc = doc();
    let bullets = doc
        .lines()
        .skip_while(|line| *line != "## Evidence before Phase B")
        .skip(1)
        .take_while(|line| !line.starts_with("##"))
        .filter_map(|line| line.strip_prefix("- "));
    let mut labels = Vec::new();
    for bullet in bullets {
        let (label, value) = bullet.split_once(':').expect("missing evidence separator");
        labels.push(label);
        let value = value.trim_start();
        assert!(
            value == "PENDING(evidence-before-phase-b)"
                || paths(value).any(|path| value.ends_with(&format!("`{path}`")) && exists(path)),
            "missing or invalid evidence: {bullet}"
        );
    }
    assert_eq!(
        labels,
        [
            "Fixture matrix",
            "Determinism report",
            "Identity stability report",
            "Unknown rate on real handlers",
            "Depth measurements on synthetic fixtures",
            "Cold throughput baseline",
            "IR version",
            "Summary version",
            "Report schema",
            "Per-version summary goldens for recursive functions",
            "Project risk register (kept outside this repository)",
        ]
    );
}

#[test]
fn exit_report_paths_exist() {
    let mut count = 0;
    for span in paths(&doc()) {
        assert!(exists(span), "missing or empty: {span}");
        count += 1;
    }
    assert!(count >= 10, "only found {count} paths");
}

#[test]
fn exit_report_makes_no_verdict_or_private_claims() {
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
        let step = matches!(
            word.as_bytes(),
            [b'A'..=b'C' | b'M' | b'U', b'0'..=b'9', ..]
        );
        assert!(
            !step && !decision && !matches!(word.as_bytes(), [b'F', b'1'..=b'7']),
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

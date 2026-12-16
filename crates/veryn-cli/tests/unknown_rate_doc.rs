use std::fs;
use std::path::Path;

const HEADINGS: [&str; 6] = [
    "## Threshold",
    "## Results by repository",
    "## Unknown handler obligations by cause",
    "## SQL outside the Phase A subset",
    "## Repositories without a number",
    "## Not covered",
];

const ALLOWED_COMMANDS: [&str; 2] = [
    "veryn analyze <repository> --coverage --format json",
    "cargo test -p veryn-cli --test unknown_rate_doc",
];

fn doc() -> String {
    fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/unknown-rate-real.md"
    ))
    .unwrap()
}

const REPOS: &str = "## Results by repository";
const CAUSES: &str = "## Unknown handler obligations by cause";

fn section_table<'a>(text: &'a str, heading: &str) -> Option<Vec<Vec<&'a str>>> {
    let width = match heading {
        REPOS => 9,
        CAUSES => 3,
        _ => return None,
    };
    let rows = text
        .lines()
        .skip_while(|line| *line != heading)
        .skip(1)
        .take_while(|line| !line.starts_with("## "))
        .map(str::trim)
        .enumerate()
        .filter(|(_, line)| line.starts_with('|'))
        .collect::<Vec<_>>();
    if rows.windows(2).any(|w| w[0].0 + 1 != w[1].0) {
        return None;
    }
    let rows = rows
        .into_iter()
        .map(|(_, line)| {
            let cells = line
                .strip_prefix('|')?
                .strip_suffix('|')?
                .split('|')
                .map(str::trim)
                .collect::<Vec<_>>();
            (cells.len() == width).then_some(cells)
        })
        .collect::<Option<Vec<_>>>()?;
    rows.get(1)?.iter().all(|s| *s == "---").then_some(rows)
}

#[test]
fn rate_tables_reject_extra_columns() {
    let text = doc().replace("\r\n", "\n");
    for heading in [REPOS, CAUSES] {
        // The three-column separator is also a prefix of the nine-column one.
        let section = &text[text.find(heading).unwrap()..];
        for newline in ["\n", "\r\n"] {
            let doc = section.replace('\n', newline);
            assert!(section_table(&doc, heading).is_some());
            for line in section
                .lines()
                .skip(1)
                .take_while(|s| !s.starts_with("## "))
                .filter(|s| s.starts_with('|'))
                .skip(1)
            {
                for gap in ["", "plain prose"] {
                    let split = doc.replacen(line, &format!("{gap}{newline}{line}"), 1);
                    assert!(
                        section_table(&split, heading).is_none(),
                        "gap before {line}"
                    );
                }
            }
            for line in section.lines().filter(|s| s.starts_with('|')).take(3) {
                assert!(
                    section_table(&doc.replacen(line, &format!("{line}|"), 1), heading).is_none(),
                    "{line}"
                );
            }
        }
    }
}

fn repo_path_exists(span: &str) -> bool {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(span);
    path.is_file() || (path.is_dir() && path.read_dir().unwrap().next().is_some())
}

#[test]
fn unknown_rate_doc_has_every_section() {
    let doc = doc();
    assert_eq!(
        doc.lines().next(),
        Some("# Unknown rate on real handler code")
    );
    let headings: Vec<_> = doc.lines().filter(|line| line.starts_with("## ")).collect();
    assert_eq!(headings, HEADINGS);
}

#[test]
fn unknown_rate_doc_arithmetic_is_consistent() {
    let doc = doc();

    let repo_rows = section_table(&doc, REPOS).expect("nine-column repository table");
    assert!(repo_rows.len() >= 3, "expected repository table rows");
    assert_eq!(
        repo_rows[0],
        [
            "Repository",
            "Language",
            "Source files",
            "Handler obligations",
            "Unknown",
            "Unknown share",
            "StaticCandidate",
            "EstablishedUnderModel",
            "Other obligations",
        ]
    );
    let mut numbered_unknown = None;
    for row in &repo_rows[2..] {
        assert_eq!(row.len(), 9, "bad repository row: {row:?}");
        let handler: usize = row[3].parse().expect("handler obligations count");
        if handler == 0 {
            continue;
        }
        let unknown: usize = row[4].parse().expect("unknown count");
        let share = row[5];
        let static_candidate: usize = row[6].parse().expect("static candidate count");
        let established: usize = row[7].parse().expect("established count");
        assert_eq!(
            unknown + static_candidate + established,
            handler,
            "verdict counts must sum to handler obligations for {}",
            row[0]
        );
        let expected_share = format!("{:.1} percent", (unknown as f64) * 100.0 / (handler as f64));
        assert_eq!(
            share, expected_share,
            "unknown share mismatch for {}",
            row[0]
        );
        if numbered_unknown.is_none() {
            numbered_unknown = Some(unknown);
        }
    }
    let unknown_total = numbered_unknown.expect("at least one numbered repository row");

    let cause_rows = section_table(&doc, CAUSES).expect("three-column cause table");
    assert!(cause_rows.len() >= 3, "expected cause table rows");
    assert_eq!(
        cause_rows[0],
        [
            "Cause",
            "Obligations listing it",
            "Obligations with only this cause",
        ]
    );
    let mut only_sum = 0usize;
    for row in &cause_rows[2..] {
        assert_eq!(row.len(), 3, "bad cause row: {row:?}");
        let listing: usize = row[1].parse().expect("listing count");
        assert!(
            listing <= unknown_total,
            "cause {} listing ({listing}) exceeds unknown total ({unknown_total})",
            row[0]
        );
        let only: usize = row[2].parse().expect("only-this-cause count");
        assert!(
            only <= listing,
            "cause {} only ({only}) exceeds listing ({listing})",
            row[0]
        );
        only_sum += only;
    }
    assert!(
        only_sum <= unknown_total,
        "sum of only-this-cause ({only_sum}) exceeds unknown total ({unknown_total})"
    );
}

#[test]
fn unknown_rate_doc_is_counts_only() {
    let doc = doc();
    for line in doc.lines() {
        assert_eq!(
            line.matches('`').count() % 2,
            0,
            "unpaired backtick: {line}"
        );
        for span in line.split('`').skip(1).step_by(2) {
            let allowed_cmd = ALLOWED_COMMANDS.contains(&span);
            let allowed_path = (span.starts_with("docs/") || span.starts_with("crates/"))
                && !span.starts_with('/')
                && !span.contains('*')
                && !span.contains("..")
                && repo_path_exists(span);
            assert!(
                allowed_cmd || allowed_path,
                "disallowed backticked span: `{span}`"
            );
        }
    }

    for token in doc.split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '.' | '_' | '-')) {
        let trimmed = token.trim_end_matches('.').to_ascii_lowercase();
        for ext in [".ts", ".tsx", ".js", ".py"] {
            assert!(
                !trimmed.ends_with(ext),
                "source-file suffix {ext} found in token: {token}"
            );
        }
    }

    for marker in [
        concat!("/Use", "rs/"),
        concat!("/pri", "vate/"),
        concat!("/ho", "me/"),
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

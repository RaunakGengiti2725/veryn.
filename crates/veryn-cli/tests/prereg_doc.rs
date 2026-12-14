use std::{fs, path::Path};

fn document() -> String {
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    fs::read_to_string(root.join("benchmarks/PREREGISTRATION.md")).unwrap()
}

fn rows<'a>(doc: &'a str, section: &str, header: &str) -> Vec<[&'a str; 5]> {
    let mut table = doc
        .split_once(section)
        .unwrap()
        .1
        .lines()
        .take_while(|line| !line.starts_with("## "))
        .filter(|line| line.starts_with('|'));
    assert_eq!(table.next(), Some(header));
    assert!(table.next().unwrap().starts_with("|---"));
    table
        .map(|line| {
            line.strip_prefix('|')
                .unwrap()
                .strip_suffix('|')
                .unwrap()
                .split('|')
                .map(str::trim)
                .collect::<Vec<_>>()
                .try_into()
                .unwrap()
        })
        .collect()
}

#[test]
fn prereg_doc_has_sections_in_order() {
    let doc = document();
    let headings: Vec<_> = doc.lines().filter(|line| line.starts_with('#')).collect();
    assert_eq!(
        headings,
        [
            "# VerynBench pre-registration",
            "## Research questions and targets",
            "## Datasets",
            "## Dataset pins",
            "## Arms",
            "## Metrics and scoring",
            "## Comparison rules",
            "## Threats to validity",
            "## Amendments",
        ]
    );
}

#[test]
fn prereg_doc_rq_table_is_complete() {
    let doc = document();
    let questions = rows(
        &doc,
        "## Research questions and targets\n",
        "| ID | Question | Metric | Dataset | Target |",
    );
    assert_eq!(questions.len(), 6);
    for (i, row) in questions.iter().enumerate() {
        assert_eq!(row[0], format!("RQ{}", i + 1));
        assert!(row.iter().all(|cell| !cell.is_empty()));
        assert!(row[4].bytes().any(|b| b.is_ascii_digit()), "{row:?}");
    }
}

fn hex(value: &str, len: usize) -> bool {
    value.len() == len && value.bytes().all(|b| b.is_ascii_hexdigit())
}

fn iso_date(value: &str) -> bool {
    if value.len() != 10
        || !value.bytes().enumerate().all(|(i, b)| match i {
            4 | 7 => b == b'-',
            _ => b.is_ascii_digit(),
        })
    {
        return false;
    }
    let year = value[..4].parse::<u32>().unwrap();
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let days = match &value[5..7] {
        "02" if leap => 29,
        "02" => 28,
        "04" | "06" | "09" | "11" => 30,
        "01" | "03" | "05" | "07" | "08" | "10" | "12" => 31,
        _ => return false,
    };
    (1..=days).contains(&value[8..].parse::<u32>().unwrap())
}

#[test]
fn prereg_doc_pins_are_pending_or_valid() {
    let doc = document();
    let pins = rows(
        &doc,
        "## Dataset pins\n",
        "| Dataset | Source | Version or commit | Retrieved (UTC) | Case list sha256 |",
    );
    for id in ["B1", "B2", "B4"] {
        assert_eq!(pins.iter().filter(|row| row[0] == id).count(), 1, "{id}");
    }
    for [id, source, version, date, hash] in pins {
        let fields = [source, version, date, hash];
        if fields == ["pending"; 4] {
            continue;
        }
        assert!(
            fields.iter().all(|s| !s.is_empty() && *s != "pending"),
            "{id}"
        );
        let release = version.strip_prefix('v').unwrap_or(version);
        let numbered = release
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
            && (release.contains('.') || version.starts_with('v'));
        assert!(hex(version, 40) || numbered, "{id}: {version}");
        assert!(iso_date(date), "{id}: {date}");
        assert!(hex(hash, 64), "{id}: {hash}");
    }
}

#[test]
fn prereg_doc_has_no_results() {
    let doc = document();
    assert!(!doc.lines().any(|line| line.trim() == "## Results"));
    assert!(doc.contains("No sentence in this repository says veryn beats or replaces a named product unless a harness-measured result on a stated benchmark supports it."));
    assert!(doc.contains("F2 = 5PR / (4P + R)"));
    assert!(doc.contains("Unknown is reported as its own count; it is never counted as a detection or as a clean result."));
    assert!(
        !doc.split_once("## Amendments\n")
            .unwrap()
            .1
            .trim()
            .is_empty()
    );
}

#[test]
fn prereg_doc_names_no_product() {
    let doc = document().to_ascii_lowercase();
    for name in ["coderabbit", "greptile", "qodo", "semgrep", "codeql"] {
        assert!(!doc.contains(name), "unexpected comparator: {name}");
    }
}

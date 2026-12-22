#[path = "support/guide.rs"]
mod guide;

use guide::{blocks, hidden, paragraphs};
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::{
        OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
    time::SystemTime,
};

const GUIDE: &str = include_str!("../../../docs/diff.md");

struct Fixtures(PathBuf);

impl Fixtures {
    fn new(names: &[&str]) -> Self {
        fn copy(from: &Path, to: &Path) {
            fs::create_dir(to).unwrap();
            for entry in fs::read_dir(from).unwrap() {
                let entry = entry.unwrap();
                let target = to.join(entry.file_name());
                if entry.file_type().unwrap().is_dir() {
                    copy(&entry.path(), &target);
                } else {
                    fs::copy(entry.path(), target).unwrap();
                }
            }
        }
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "diff-guide-{}-{nonce}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/ts");
        for name in names {
            copy(&fixtures.join(name), &dir.join(name));
        }
        Self(dir)
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_veryn"))
            .current_dir(&self.0)
            .arg("diff")
            .args(args)
            .output()
            .unwrap()
    }
}

impl Drop for Fixtures {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

struct Reports {
    docs: Vec<Value>,
    exits: [Output; 4],
}

fn reports() -> &'static Reports {
    static RUNS: OnceLock<Reports> = OnceLock::new();
    RUNS.get_or_init(|| {
        let (base, twin, clean) = ("f03_alt_branch_join", "f03_twin", "label_exit");
        let (other, candidate, unknown) = (
            "u_unresolved_sql_template",
            "f06_rebind_cold_v2",
            "u_dynamic_call",
        );
        let fixtures = Fixtures::new(&[base, twin, clean, other, candidate, unknown]);
        let docs = [
            (base, twin),
            (twin, base),
            (clean, clean),
            (base, other),
            (other, base),
            (candidate, unknown),
            (unknown, candidate),
        ]
        .map(|(a, b)| {
            let out = fixtures.run(&[a, b, "--format", "json"]);
            assert!(matches!(out.status.code(), Some(0 | 3)), "{out:?}");
            serde_json::from_slice(&out.stdout).unwrap()
        });
        Reports {
            docs: docs.into(),
            exits: [
                fixtures.run(&[clean, clean]),
                fixtures.run(&[base, twin]),
                fixtures.run(&[base, "absent"]),
                fixtures.run(&[]),
            ],
        }
    })
}

/// The cells of a table row. Only one pipe on each side is a border; one more
/// adds an empty cell, as it does in Markdown.
fn cells(row: &str) -> Vec<&str> {
    let row = row.strip_prefix('|').unwrap_or(row);
    let row = row.strip_suffix('|').unwrap_or(row);
    row.split('|').map(str::trim).collect()
}

/// The data rows of the only table in `section`. The rows must be on consecutive
/// lines, with a blank line above the header and below the last row.
fn table(guide: &str, section: &str, columns: &[&str]) -> Result<Vec<Vec<String>>, String> {
    let mut rows = Vec::new();
    let mut numbers: Vec<usize> = Vec::new();
    for line in blocks(guide, section).iter().filter(|s| s.starts_with('|')) {
        let mut cells: Vec<_> = cells(line).into_iter().map(str::to_owned).collect();
        numbers.push(cells.remove(0).parse().unwrap());
        if cells.len() != columns.len() {
            return Err(format!("{section} row: {line}"));
        }
        rows.push(cells);
    }
    if rows.len() < 3 || rows[0] != columns || !rows[1].iter().all(|s| s == "---") {
        return Err(format!("{section} table"));
    }
    if numbers.windows(2).any(|pair| pair[0] + 1 != pair[1]) {
        return Err(format!("{section} rows are not consecutive"));
    }
    let blank = |number: usize| {
        let line = guide.lines().nth(number).unwrap_or_default();
        line.trim_matches([' ', '\t', '\r']).is_empty()
    };
    if !blank(numbers[0] - 1) || !blank(numbers[numbers.len() - 1] + 1) {
        return Err(format!("{section} table needs a blank line on each side"));
    }
    Ok(rows.split_off(2))
}

fn check(guide: &str) -> Result<(), String> {
    let classes = table(guide, "Classes", &["Class", "Rule", "Needs attention"])?;
    let exits = table(guide, "Exit status", &["Code", "Meaning"])?;
    let runs = reports();
    let names: Vec<_> = classes.iter().map(|row| row[0].trim_matches('`')).collect();
    let mut seen = [false; 7];
    for doc in &runs.docs {
        let counts = doc["counts"].as_object().ok_or("missing counts")?;
        if names.len() != 7
            || counts.len() != names.len()
            || counts.keys().any(|k| !names.contains(&k.as_str()))
        {
            return Err(format!("class names: {names:?}"));
        }
        let mut attention = 0;
        let mut previous = 0;
        for entry in doc["entries"].as_array().ok_or("missing entries")? {
            let index = names
                .iter()
                .position(|name| entry["class"] == *name)
                .ok_or("unknown class")?;
            if index < previous {
                return Err("class order".into());
            }
            previous = index;
            seen[index] = true;
            let expected = match classes[index][2].as_str() {
                "always" => true,
                "no" => false,
                condition if names[index] == "added" => {
                    let state = condition
                        .strip_prefix("unless head is `")
                        .and_then(|s| s.strip_suffix('`'))
                        .ok_or("added condition")?;
                    entry["head"]["state"] != state
                }
                "only from `Unknown` to `StaticCandidate`" if names[index] == "changed" => {
                    entry["base"]["state"] == "Unknown"
                        && entry["head"]["state"] == "StaticCandidate"
                }
                _ => return Err("attention cell".into()),
            };
            if entry["attention"] != expected {
                return Err(format!("attention for {}", names[index]));
            }
            attention += usize::from(expected);
        }
        if doc["attention"] != attention {
            return Err("attention total".into());
        }
    }
    if seen.contains(&false) {
        return Err(format!("fixture class coverage: {seen:?}"));
    }
    let meanings = [
        "both sides comparable",
        "an attention item",
        "an I/O or analysis error",
        "usage error",
    ];
    if exits.len() != meanings.len() {
        return Err("exit rows".into());
    }
    for (i, (meaning, out)) in meanings.iter().zip(&runs.exits).enumerate() {
        let row = exits
            .iter()
            .find(|r| r[1].starts_with(meaning))
            .ok_or("exit meaning")?;
        if row[0].parse::<i32>().ok() != out.status.code() {
            return Err(format!("exit code for {meaning}"));
        }
        if i >= 2 && (!out.stdout.is_empty() || !row[1].ends_with("nothing is written to stdout")) {
            return Err("error stdout".into());
        }
    }
    let summary = paragraphs(guide, "Summary").join(" ");
    let quote = |prefix: &str| {
        summary
            .split_once(prefix)
            .and_then(|(_, s)| s.split_once('`'))
            .map(|(s, _)| s)
            .ok_or_else(|| format!("summary: {prefix}"))
    };
    let title = quote("The first line is always `")?;
    let examples = blocks(guide, "Summary");
    let example = examples
        .iter()
        .find_map(|s| s.strip_prefix("\0example: "))
        .ok_or("summary example")?;
    let closing = quote("Only exit 0 ends with `")?;
    for (i, out) in runs.exits[..2].iter().enumerate() {
        let text = std::str::from_utf8(&out.stdout).unwrap();
        if text.lines().next() != Some(title) {
            return Err("summary title".into());
        }
        if (text.lines().last() == Some(closing)) != (out.status.code() == Some(0))
            || (i == 1 && text.contains(closing))
        {
            return Err("closing sentence".into());
        }
        let counts = &runs.docs[if i == 0 { 2 } else { 0 }]["counts"];
        let line = names
            .iter()
            .map(|n| format!("{n}={}", counts[*n]))
            .collect::<Vec<_>>()
            .join(" ");
        if !text.lines().any(|s| s == line) {
            return Err("class order or counts".into());
        }
        if i == 1 && !text.lines().any(|s| s == example) {
            return Err("summary example".into());
        }
    }
    Ok(())
}

#[test]
fn diff_classes_match_guide() {
    check(GUIDE).unwrap();
    let guide = GUIDE.replace("\r\n", "\n");
    check(&guide.replace('\n', "\r\n")).unwrap();
}

#[test]
fn diff_classes_reject_drift() {
    // The markers below use LF, so the variants start from LF text.
    let guide = GUIDE.replace("\r\n", "\n");
    let reject = |changed: String, why: &str| {
        let error = check(&changed).expect_err(why);
        assert!(error.contains(why), "{why}: {error}");
    };
    let table = guide
        .split_once("first matching rule wins:\n\n")
        .unwrap()
        .1
        .split_once("\n\n")
        .unwrap()
        .0;
    for changed in hidden(table) {
        reject(guide.replace(table, &changed), "Classes table");
    }
    reject(
        guide.replace("only from `Unknown` to `StaticCandidate`", "no"),
        "attention for changed",
    );
    let mut lines: Vec<_> = table.lines().collect();
    lines.swap(2, 3);
    reject(guide.replace(table, &lines.join("\n")), "class order");
    reject(
        guide.replace(table, &format!("{table}\n| `extra` | none | no |")),
        "class names",
    );
    reject(
        guide.replacen("| always |", "| no |", 1),
        "attention for removed",
    );
    reject(
        guide
            .replace("| 1 |", "| tmp |")
            .replace("| 64 |", "| 1 |")
            .replace("| tmp |", "| 64 |"),
        "exit code",
    );
    reject(
        guide.replace("no lost protections", "no lost items"),
        "closing sentence",
    );
    reject(guide.replace(":9:9 query", ":9:8 query"), "summary example");
    reject(
        guide.replace("```text\nlost", "````text\nlost"),
        "summary example",
    );
}

#[test]
fn tables_must_be_unbroken() {
    // The markers below use LF, so the variants start from LF text.
    let guide = GUIDE.replace("\r\n", "\n");
    let separate = "rows are not consecutive";
    let beside = "table needs a blank line on each side";
    let classes = "|---|---|---|\n";
    let exits = "|---|---|\n";
    let classes_end = "| `unchanged` | same state | no |\n";
    let exits_end = "| 64 | usage error; nothing is written to stdout |\n";
    for (section, anchor, inserted, why) in [
        ("Classes", classes, "\n", separate),
        ("Classes", "| `added` |", "\n", separate),
        ("Classes", "| `unchanged` |", "\n", separate),
        ("Classes", "| `unchanged` |", "\nSome prose.\n\n", separate),
        ("Classes", "| `unchanged` |", "Some prose.\n", separate),
        ("Classes", "| `unchanged` |", "<!-- x -->\n", separate),
        ("Classes", "| `unchanged` |", "```\ncode\n```\n", separate),
        ("Classes", "| `unchanged` |", "\n    code\n\n", separate),
        ("Classes", "| Class |", "Some prose.\n", beside),
        ("Classes", "\nA lost obligation", "Some prose.\n", beside),
        (
            "Classes",
            "A lost obligation",
            "| `x` | x | no |\n\n",
            separate,
        ),
        ("Exit status", exits, "\n", separate),
        ("Exit status", "| 3 |", "\n", separate),
        ("Exit status", "| 64 |", "\n", separate),
        ("Exit status", "| Code |", "Some prose.\n", beside),
        ("Exit status", "\n## Summary", "Some prose.\n", beside),
    ] {
        // "|---|---|\n" is also the end of the longer separator.
        let at = if anchor == exits {
            guide.find("\n|---|---|\n").unwrap() + 1
        } else {
            assert_eq!(guide.matches(anchor).count(), 1, "{anchor}");
            guide.find(anchor).unwrap()
        };
        let changed = format!("{}{inserted}{}", &guide[..at], &guide[at..]);
        for text in [changed.replace('\n', "\r\n"), changed] {
            let error = check(&text).expect_err(anchor);
            assert_eq!(error, format!("{section} {why}"), "{anchor}: {inserted}");
        }
    }
    // An extra pipe on either side of the header or the separator.
    for (section, row) in [
        ("Classes", "\n| Class | Rule | Needs attention |\n"),
        ("Classes", "\n|---|---|---|\n"),
        ("Exit status", "\n| Code | Meaning |\n"),
        ("Exit status", "\n|---|---|\n"),
    ] {
        assert_eq!(guide.matches(row).count(), 1, "{row}");
        let row = row.trim();
        for extra in [format!("{row}|"), format!("|{row}")] {
            let changed = guide.replace(&format!("\n{row}\n"), &format!("\n{extra}\n"));
            for text in [changed.replace('\n', "\r\n"), changed] {
                let error = check(&text).expect_err(&extra);
                assert!(error.starts_with(&format!("{section} row: ")), "{error}");
            }
        }
    }
    for end in [classes_end, exits_end] {
        assert_eq!(guide.matches(end).count(), 1, "{end}");
        check(&guide.replace(end, &format!("{end}  \t\n"))).unwrap();
    }
}

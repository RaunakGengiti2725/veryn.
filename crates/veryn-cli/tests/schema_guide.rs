#[path = "support/guide.rs"]
mod guide;

#[expect(
    dead_code,
    reason = "The index checks real documents without collecting coverage inventories."
)]
#[path = "support/schema.rs"]
mod schema;

use guide::{blocks, paragraphs};
use schema::Schema;
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

const GUIDE: &str = include_str!("../../../docs/schemas/README.md");
const DIR: &str = "../../docs/schemas";
/// The data rows of the only table in `section`. The rows must be on consecutive
/// lines, with a blank line above the header and below the last row.
fn table(guide: &str, section: &str, columns: &[&str]) -> Result<Vec<Vec<String>>, String> {
    let mut rows = Vec::new();
    let mut numbers: Vec<usize> = Vec::new();
    for line in blocks(guide, section).iter().filter(|s| s.starts_with('|')) {
        let mut cells: Vec<_> = line
            .trim_matches('|')
            .split('|')
            .map(|s| s.trim().to_owned())
            .collect();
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

fn copy_fixture(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for file in fs::read_dir(from).unwrap().map(Result::unwrap) {
        let dest = to.join(file.file_name());
        if file.file_type().unwrap().is_dir() {
            copy_fixture(&file.path(), &dest);
        } else {
            assert!(file.file_type().unwrap().is_file());
            fs::copy(file.path(), dest).unwrap();
        }
    }
}
fn examples() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "schema-guide-{}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&dir).unwrap();
    for fixture in [
        "ts/f03_alt_branch_join",
        "ts/f03_twin",
        "universal/mixed",
        "shadow/basic",
        "links/typescript",
        "links-rpc/go",
    ] {
        let path = Path::new("fixtures").join(fixture);
        copy_fixture(&Path::new("../..").join(&path), &dir.join(path));
    }
    dir
}

fn code(cell: &str) -> Result<&str, String> {
    cell.strip_prefix('`')
        .and_then(|s| s.strip_suffix('`'))
        .ok_or_else(|| format!("expected inline code: {cell}"))
}
fn check(guide: &str) -> Result<(), String> {
    let lf = guide.replace("\r\n", "\n");
    let intro = lf
        .split_once("\n## ")
        .map(|(head, _)| head)
        .unwrap_or(&lf)
        .lines()
        .map(str::trim)
        .collect::<Vec<_>>()
        .join(" ");
    if !intro.contains("JSON Schema Draft 2020-12") {
        return Err("missing draft 2020-12 statement".into());
    }
    if !intro.contains("describe only the current formats.") {
        return Err("missing current formats statement".into());
    }
    let after_table = paragraphs(guide, "Schema files")
        .into_iter()
        .filter(|p| !p.starts_with('|'))
        .collect::<Vec<_>>()
        .join(" ");
    if !after_table.contains("It uses `schema_version = 0` instead of `schema`.") {
        return Err("missing schema_version = 0 statement".into());
    }
    if !after_table.contains("It does not write `policy.toml`.") {
        return Err("missing does not write policy.toml statement".into());
    }
    let rows = table(
        guide,
        "Schema files",
        &[
            "File",
            "`schema`",
            "Example command",
            "What the schema cannot check",
        ],
    )?;
    let mut files: BTreeSet<String> = fs::read_dir(DIR)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.ends_with(".schema.json"))
        .collect();
    for row in &rows {
        let (label, file) = row[0]
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(')'))
            .and_then(|s| s.split_once("]("))
            .ok_or("file link")?;
        if label != file || !files.remove(file) {
            return Err(format!("unexpected file {file}"));
        }
        let root: Value =
            serde_json::from_slice(&fs::read(Path::new(DIR).join(file)).unwrap()).unwrap();
        if root["$schema"] != "https://json-schema.org/draft/2020-12/schema"
            || !row[3].ends_with('.')
        {
            return Err(format!("draft or limitation for {file}"));
        }
        let expected = root["properties"]["schema"]["const"]
            .as_str()
            .map(|id| format!("`{id}`"))
            .unwrap_or_else(|| "None".into());
        let expected_file = match root["properties"]["schema"]["const"].as_str() {
            Some(id) => format!("{}.schema.json", id.replace('/', "-")),
            None => "veryn-policy-0.schema.json".to_string(),
        };
        if expected != row[1] || expected_file != file {
            return Err(format!("identifier for {file}"));
        }
    }
    if !files.is_empty() {
        return Err(format!("missing rows: {files:?}"));
    }
    let dir = examples();
    for row in rows {
        let command = code(&row[2])?;
        let args = command
            .strip_prefix("veryn ")
            .ok_or("command prefix")?
            .split_ascii_whitespace()
            .collect::<Vec<_>>();
        // Run only the documented, local examples, without a shell or arbitrary paths.
        if !matches!(
            args.first(),
            Some(&("analyze" | "links" | "review" | "diff" | "shadow" | "init"))
        ) || args
            .iter()
            .any(|a| a.contains("..") || a.contains(':') || a.starts_with('/') || a.contains('\\'))
            || args.contains(&"init") && !args.contains(&"--print")
        {
            return Err(format!("command: {command}"));
        }
        let policy_before = if row[1] == "None" {
            let target = dir.join(args[1]).join("policy.toml");
            Some((target.clone(), fs::read(&target).ok()))
        } else {
            None
        };
        let out = Command::new(env!("CARGO_BIN_EXE_veryn"))
            .current_dir(&dir)
            .args(&args)
            .output()
            .unwrap();
        if !(out.status.success() || (args[0] == "diff" && out.status.code() == Some(3))) {
            return Err(format!("{command}: {out:?}"));
        }
        if let Some((target, before)) = policy_before {
            if dir.join("policy.toml").exists() || fs::read(&target).ok() != before {
                return Err("init --print wrote policy.toml".into());
            }
            let empty = dir.join("init-no-policy");
            fs::create_dir(&empty).unwrap();
            let check_empty = Command::new(env!("CARGO_BIN_EXE_veryn"))
                .current_dir(&dir)
                .args(["init", "init-no-policy", "--print"])
                .output()
                .unwrap();
            if !check_empty.status.success() || empty.join("policy.toml").exists() {
                return Err("init --print created policy.toml".into());
            }
        }
        if args[0] == "diff" {
            fs::write(dir.join("diff.json"), &out.stdout).unwrap();
        }
        if row[1] == "None" {
            let text = String::from_utf8(out.stdout).unwrap();
            let active: Vec<_> = text
                .lines()
                .map(str::trim)
                .filter(|s| !s.is_empty() && !s.starts_with('#'))
                .collect();
            if active != ["schema_version = 0"] {
                return Err(format!("draft: {active:?}"));
            }
            // The helper initializes its private state from a JSON report schema.
            let mut schema = Schema::load("veryn.analysis/0");
            schema.root = serde_json::from_str(include_str!(
                "../../../docs/schemas/veryn-policy-0.schema.json"
            ))
            .unwrap();
            if !schema.accepts(&json!({"schema_version":0})) {
                return Err("draft schema".into());
            }
        } else {
            let id = code(&row[1])?;
            let bytes = if id == "veryn-stats/1" {
                fs::read(dir.join("counts.json")).map_err(|e| e.to_string())?
            } else {
                out.stdout
            };
            let doc: Value =
                serde_json::from_slice(&bytes).map_err(|e| format!("{command}: {e}"))?;
            if doc["schema"] != id || !Schema::load(id).accepts(&doc) {
                return Err(format!("output of {command}: expected {id}"));
            }
        }
    }
    Ok(())
}

#[test]
fn schema_examples() {
    check(GUIDE).unwrap();
}

#[test]
fn table_controls() {
    let lf = GUIDE.replace("\r\n", "\n");
    let row = lf
        .lines()
        .find(|s| s.starts_with("| [veryn.diff-"))
        .unwrap();
    let missing = lf.replace(&format!("{row}\n"), "");
    let extra = lf.replace(
        row,
        &format!("{row}\n{}", row.replace("veryn.diff-0", "invented-0")),
    );
    let exchanged = lf
        .replace("`veryn.diff/0`", "`swap`")
        .replace("`veryn.shadow/0`", "`veryn.diff/0`")
        .replace("`swap`", "`veryn.shadow/0`");
    let wrong_draft = lf.replace("Draft 2020-12", "Draft 07");
    let wrong_formats = lf.replace("only the current formats", "old and current formats");
    let wrong_version = lf.replace("`schema_version = 0`", "`schema_version = 1`");
    let writes_policy = lf.replace(
        "It does not write `policy.toml`.",
        "It writes `policy.toml`.",
    );
    for end in ["\n", "\r\n"] {
        check(&lf.replace('\n', end)).unwrap();
        for (doc, reason) in [
            (&missing, "missing rows"),
            (&extra, "unexpected file"),
            (&exchanged, "identifier for"),
            (&wrong_draft, "missing draft 2020-12 statement"),
            (&wrong_formats, "missing current formats statement"),
            (&wrong_version, "missing schema_version = 0 statement"),
            (
                &writes_policy,
                "missing does not write policy.toml statement",
            ),
        ] {
            let e = check(&doc.replace('\n', end)).unwrap_err();
            assert!(e.contains(reason), "{e}");
        }
    }
}

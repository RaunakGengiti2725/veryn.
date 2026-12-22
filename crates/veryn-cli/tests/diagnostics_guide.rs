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

const GUIDE: &str = include_str!("../../../docs/diagnostics.md");

struct Fixtures(PathBuf);

impl Fixtures {
    fn new(names: &[&str]) -> Self {
        fn copy(from: &Path, to: &Path) {
            fs::create_dir_all(to).unwrap();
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
            "diagnostics-guide-{}-{nonce}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for name in names {
            copy(&fixtures.join(name), &dir.join(name));
        }
        Self(dir)
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_veryn"))
            .current_dir(&self.0)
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

const TOP: &str = "Read cold diagnostics";
const MATCH: &str = "Match a diagnostic to the report";
const COVER: &str = "Check coverage";
const PATHS: &str = "Paths and exit codes";
const PROJECT: &str = "fixtures/ts/cp01_workspace_family";

fn example(guide: &str, title: &str) -> Result<String, String> {
    let lines = blocks(guide, title);
    let examples: Vec<_> = lines
        .iter()
        .filter_map(|s| s.strip_prefix("\0example: "))
        .collect();
    match examples.as_slice() {
        [line] => Ok(line.to_string()),
        _ => Err(format!("missing or extra example in {title}")),
    }
}

fn require(text: &str, sentence: &str) -> Result<(), String> {
    if text.matches(sentence).count() != 1 {
        return Err(format!("expected once: {sentence}"));
    }
    Ok(())
}

fn output(out: Output) -> String {
    assert_eq!(out.status.code(), Some(0), "{:?}", out.stderr);
    String::from_utf8(out.stdout).unwrap()
}

// Read the two kinds of verdict arms separately: resolved classes can share a severity.
fn classes() -> Vec<(String, String)> {
    let arms = include_str!("../src/gcc.rs")
        .split_once("fn verdict(")
        .unwrap()
        .1
        .split_once("pub fn render(")
        .unwrap()
        .0;
    let mut result = Vec::new();
    let mut pending = Vec::new();
    let mut unknown = false;
    for line in arms.lines() {
        for part in line.split("ResolvedClass::").skip(1) {
            pending.push(part.split_whitespace().next().unwrap().to_owned());
        }
        if let Some((_, state)) = line.split_once("TaskState::") {
            let name = state.split(['(', ' ']).next().unwrap();
            if name != "Resolved" {
                pending.push(name.to_owned());
                unknown = name == "Unknown";
            }
        }
        if let Some(severity) = line
            .split('"')
            .nth(1)
            .filter(|s| matches!(*s, "warning" | "note"))
        {
            assert!(!pending.is_empty());
            if unknown {
                assert!(line.contains("\"Unknown("));
                unknown = false;
            }
            result.extend(pending.drain(..).map(|name| (name, severity.to_owned())));
        }
    }
    assert!(pending.is_empty());
    result.sort();
    result
}

fn check(guide: &str) -> Result<(), String> {
    // The shared section reader expects a second-level heading.
    let guide = &format!("#{guide}");
    let intro = paragraphs(guide, TOP).join(" ");
    let spellings = intro
        .strip_prefix("Run `")
        .and_then(|line| line.split_once("` to get one diagnostic per line."))
        .and_then(|(commands, _)| commands.split_once("` or `"))
        .ok_or("GCC spellings")?;
    if spellings.0 != "veryn analyze <dir> --format gcc" {
        return Err("first GCC spelling".into());
    }
    let flag = spellings
        .1
        .strip_prefix("veryn analyze <dir> ")
        .filter(|flag| *flag == "--format=gcc")
        .ok_or("second GCC spelling")?;
    require(
        &intro,
        "This view uses the same report as `--format json` and `--format summary`.",
    )?;
    require(&intro, "The first line identifies an obligation:")?;
    let command = intro
        .split('`')
        .find(|s| s.starts_with("veryn analyze fixtures/"))
        .ok_or("command")?;
    let args: Vec<_> = command.split_whitespace().collect();
    if args != ["veryn", "analyze", PROJECT, "--format", "gcc"] {
        return Err("command".into());
    }
    let first = example(guide, TOP)?;
    let observation = example(guide, MATCH)?;
    let last = example(guide, COVER)?;
    let report = paragraphs(guide, MATCH);
    let text = report.join(" ");
    let message = include_str!("../src/gcc.rs")
        .lines()
        .find_map(|line| {
            line.trim()
                .strip_prefix("out.push_str(\"warning: ")?
                .strip_suffix("\\n\");")
        })
        .ok_or("unmodeled sink renderer")?;
    require(
        &text,
        &format!("An unmodeled sink has the message `{message}`."),
    )?;
    for sentence in [
        "A gap without a location contributes to the totals without a made-up line or column.",
        "Each obligation has the form `path:line:column: severity: veryn CLASS id=ID`.",
        "Match `ID` to the task ID in JSON.",
        "Obligations follow report order, not source order.",
        "Each line ends in LF.",
        "These warnings have no task ID.",
        "`Unknown` lists the causes in report order, separated by commas inside parentheses.",
        "the dynamic call at line 26 is a separate observation from the obligation at line 27:",
    ] {
        require(&text, sentence)?;
    }
    let mut listed = Vec::new();
    for sentence in text.split(". ") {
        for severity in ["note", "warning"] {
            if let Some(names) = sentence.strip_suffix(&format!(" are {severity}s")) {
                let mut tokens = names.split('`');
                if tokens.next() != Some("") {
                    return Err("severity list".into());
                }
                while let Some(name) = tokens.next() {
                    listed.push((name.to_owned(), severity.to_owned()));
                    if !matches!(tokens.next(), Some(", " | " and " | "")) {
                        return Err("severity list".into());
                    }
                }
            }
        }
    }
    listed.sort();
    if listed != classes() {
        return Err("severity list".into());
    }
    let coverage = paragraphs(guide, COVER).join(" ");
    require(&coverage, "The last line of the example reads:")?;
    let mut fields: Vec<_> = coverage.split('`').skip(1).step_by(2).collect();
    require(
        &coverage,
        "The final two counts cover all unmodeled sinks and all obligations.",
    )?;
    fields.extend(["unmodeled_sinks", "obligations"]);
    require(
        &coverage,
        "`unknown_observations` includes observations without locations.",
    )?;
    require(
        &coverage,
        "Zero obligations do not establish that the code passed a check.",
    )?;
    let paths = paragraphs(guide, PATHS).join(" ");
    for sentence in [
        "directional controls use uppercase `%HH` escapes for each UTF-8 byte.",
        "Split the location fields before decoding the path once.",
        "Exit status 0 means the command wrote a report, even with warnings.",
        "Capture or analysis errors return 1.",
        "Invalid arguments, including `--pretty` with GCC output, return 64.",
    ] {
        require(&paths, sentence)?;
    }
    let names: Vec<_> = paths.split('`').skip(1).step_by(2).collect();
    let ["%HH", raw, escaped, "--pretty"] = names.as_slice() else {
        return Err("path example".into());
    };
    if *raw != "a:1%20.ts" {
        return Err("original path".into());
    }
    static RUN: OnceLock<(String, Value)> = OnceLock::new();
    let (gcc, json) = RUN.get_or_init(|| {
        let dir = Fixtures::new(&[PROJECT]);
        let gcc = output(dir.run(&args[1..]));
        assert_eq!(gcc, output(dir.run(&["analyze", PROJECT, flag])));
        let json =
            serde_json::from_str(&output(dir.run(&["analyze", PROJECT, "--format", "json"])))
                .unwrap();
        (gcc, json)
    });
    if !gcc.ends_with('\n') || gcc.contains('\r') {
        return Err("LF".into());
    }
    let mut lines = gcc.split_terminator('\n');
    if lines.clone().next() != Some(&first) {
        return Err("first diagnostic".into());
    }
    for obligation in json["obligations"].as_array().unwrap() {
        let line = lines.next().ok_or("missing obligation")?;
        if line.split_once(" id=").map(|(_, id)| id) != obligation["id"].as_str()
            || line.split_once(": ").map(|(at, _)| at) != obligation["site"]["at"].as_str()
        {
            return Err("report order or ID".into());
        }
    }
    if lines.next() != Some(&observation) || observation.contains(" id=") {
        return Err("observation".into());
    }
    let footer = lines.next().ok_or("footer")?;
    if lines.next().is_some() || footer != last {
        return Err("coverage example".into());
    }
    if fields
        != footer
            .split_whitespace()
            .filter_map(|item| item.split_once('=').map(|(name, _)| name))
            .collect::<Vec<_>>()
    {
        return Err("coverage fields".into());
    }
    static ESCAPED: OnceLock<String> = OnceLock::new();
    if *escaped != ESCAPED.get_or_init(|| escaped_path(raw)) {
        return Err("escaped path".into());
    }
    Ok(())
}

fn escaped_path(name: &str) -> String {
    let dir = Fixtures::new(&[PROJECT]);
    let root = dir.0.join(PROJECT);
    fs::rename(root.join("src/workspace.ts"), root.join("src").join(name)).unwrap();
    let policy = root.join("policy.toml");
    fs::write(
        &policy,
        fs::read_to_string(&policy)
            .unwrap()
            .replace("workspace.ts", name),
    )
    .unwrap();
    let gcc = output(dir.run(&["analyze", PROJECT, "--format=gcc"]));
    let encoded = gcc.split_once(':').unwrap().0.strip_prefix("src/").unwrap();
    let mut bytes = encoded.bytes();
    let mut decoded = Vec::new();
    while let Some(byte) = bytes.next() {
        decoded.push(if byte == b'%' {
            let digits = [bytes.next().unwrap(), bytes.next().unwrap()];
            u8::from_str_radix(std::str::from_utf8(&digits).unwrap(), 16).unwrap()
        } else {
            byte
        });
    }
    assert_eq!(decoded, name.as_bytes());
    encoded.to_owned()
}

#[test]
fn diagnostics_match_guide() {
    check(GUIDE).unwrap();
    check(&GUIDE.replace("\r\n", "\n").replace('\n', "\r\n")).unwrap();
    assert_eq!(escaped_path("a\u{2028}.ts"), "a%E2%80%A8.ts");
    assert_eq!(escaped_path("b\u{202e}.ts"), "b%E2%80%AE.ts");
    let parse = "fixtures/ts/u_parse_error_fatal";
    let dir = Fixtures::new(&[parse]);
    let json: Value =
        serde_json::from_str(&output(dir.run(&["analyze", parse, "--format", "json"]))).unwrap();
    // The sink of this policy matches no call, so the deep report is inside the project one.
    let observations = json["analysis"]["unknowns"].as_array().unwrap();
    assert_eq!(observations.len(), 1);
    assert!(observations[0]["at"].is_null());
    let gcc = output(dir.run(&["analyze", parse, "--format", "gcc"]));
    let deep: Vec<_> = gcc
        .lines()
        .filter(|line| line.starts_with("veryn: note: deep coverage "))
        .collect();
    assert_eq!(deep.len(), 1);
    assert!(deep[0].contains(" unknown_observations=1 "));
    assert_eq!(gcc.lines().count(), 8);
    for (args, status) in [
        (vec!["analyze", "missing", "--format", "gcc"], 1),
        (vec!["analyze", parse, "--format", "gcc", "--pretty"], 64),
        (vec!["analyze", parse, "--format", "gcc", "--invalid"], 64),
    ] {
        assert_eq!(dir.run(&args).status.code(), Some(status));
    }
}

#[test]
fn diagnostics_reject_drift() {
    let guide = GUIDE.replace("\r\n", "\n");
    let reject = |changed: String, reason: &str| {
        let Err(err) = check(&changed) else {
            panic!("accepted change to {reason}")
        };
        assert!(err.contains(reason), "{err}, expected {reason}");
    };
    for (before, after, reason) in [
        (
            "<dir> --format gcc",
            "<dir> --format json",
            "first GCC spelling",
        ),
        ("--format=gcc", "--format=json", "second GCC spelling"),
        (
            "This view uses",
            "This view does not use",
            "uses the same report",
        ),
        (
            "The first line identifies",
            "The last line identifies",
            "first line identifies",
        ),
        (
            "The last line of the example reads",
            "The first line of the example reads",
            "last line of the example",
        ),
        (
            "veryn UnmodeledSink",
            "veryn OtherSink",
            "unmodeled sink has the message",
        ),
        (
            "without a made-up line",
            "with a made-up line",
            "without a made-up line",
        ),
        ("27:9", "27:8", "first diagnostic"),
        ("26:9", "26:8", "observation"),
        ("line 26", "line 25", "dynamic call"),
        ("line 27", "line 28", "dynamic call"),
        ("Each obligation", "No obligation", "Each obligation"),
        ("not source order", "in source order", "report order"),
        ("Each line", "No line", "Each line"),
        ("have no task ID", "have a task ID", "no task ID"),
        ("`Unknown`,", "`Extra`, `Unknown`,", "severity list"),
        ("`Unknown` lists", "`Other` lists", "lists the causes"),
        ("do not establish", "establish", "do not establish"),
        ("skipped=0", "skipped=1", "coverage example"),
        ("`skipped` counts", "`other` counts", "coverage fields"),
        (
            "includes observations",
            "excludes observations",
            "without locations",
        ),
        ("each UTF-8 byte", "no UTF-8 byte", "each UTF-8 byte"),
        ("%2520", "%20", "escaped path"),
        ("a:1%20.ts", "a:1%21.ts", "original path"),
        ("output, return 64", "output, return 65", "return 64"),
        ("return 1.", "return 3.", "return 1."),
        ("status 0", "status 1", "status 0"),
    ] {
        reject(guide.replacen(before, after, 1), reason);
    }
    reject(
        guide
            .replace(" and `BoundedCheckCompleted` are notes", " are notes")
            .replace(
                "`StaticCandidate`,",
                "`BoundedCheckCompleted`, `StaticCandidate`,",
            ),
        "severity list",
    );
    for (a, b, reason) in [
        ("`skipped`", "`partial`", "coverage fields"),
        ("skipped=", "partial=", "coverage example"),
    ] {
        reject(
            guide.replace(a, "TEMP").replace(b, a).replace("TEMP", b),
            reason,
        );
    }
    for (text, reason) in [(
        "```text\nsrc/workspace.ts:26:9: warning: veryn UnknownObservation(DynamicCall)\n```",
        "missing or extra example",
    )] {
        for replacement in hidden(text) {
            reject(guide.replace(text, &replacement), reason);
        }
    }
}

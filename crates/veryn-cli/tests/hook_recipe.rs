use serde_json::{Value, json};
use std::{
    ffi::OsStr,
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
};

const BASIC: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/basic");
const KEY: &str = "VERYN_HOOK_RECIPES";
const COUNTS: &str = r#"veryn. (advisory, not a review): coverage=partial Unknown=1@15:3 StaticCandidate=1@5:3 EstablishedUnderModel=1@10:3 "a.ts""#;
const FIX: &str = r#"fix: add a check of "Allowed" for "save" by "user#0" on "other#0" on every path to "a.ts:5:3", then rerun veryn diff"#;

fn hook(root: &Path, file: &str, value: Option<&OsStr>) -> Output {
    let input = json!({"hook_event_name":"PreToolUse","cwd":root,"tool_name":"Edit",
        "tool_input":{"file_path":root.join(file),"old_string":"before","new_string":"after"}});
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_veryn"));
    cmd.args(["hook", "claude"]).env_remove(KEY);
    if let Some(v) = value {
        cmd.env(KEY, v);
    }
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.to_string().as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    out
}

fn context(out: Output) -> String {
    assert!(
        out.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    doc["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap()
        .into()
}

fn enabled(root: &Path, file: &str) -> String {
    context(hook(root, file, Some(OsStr::new("1"))))
}

struct Project(PathBuf);

impl Project {
    fn new(file: &str, source: &str, policy: &str) -> Self {
        static ID: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "veryn-recipe-{}-{}",
            std::process::id(),
            ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        fs::write(root.join("policy.toml"), policy).unwrap();
        let path = root.join(file);
        let parent = path.parent().unwrap();
        fs::create_dir_all(parent).unwrap();
        fs::write(&path, source).unwrap();
        fs::copy(Path::new(BASIC).join("b.ts"), parent.join("lib.ts")).unwrap();
        Self(root)
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn source() -> String {
    include_str!("data/basic/a.ts").replace("./b", "./lib")
}

fn policy() -> String {
    include_str!("data/basic/policy.toml").replace("./b", "./lib")
}

#[test]
fn hook_recipe_off_by_default() {
    for value in [None, Some(OsStr::new("0"))] {
        assert_eq!(context(hook(Path::new(BASIC), "a.ts", value)), COUNTS);
    }
}

#[test]
fn hook_recipe_static_candidate() {
    assert_eq!(
        enabled(Path::new(BASIC), "a.ts"),
        format!("{COUNTS}\n{FIX}")
    );
}

#[test]
fn hook_recipe_skips_unknown_and_established() {
    let project = Project::new(
        "a.ts",
        &source().replace("save(other)", "save(item)").replace(
            "export function saveOther(user, item, other) {",
            "export async function saveOther(user, id, other) { const item = await load(id);",
        ),
        &policy(),
    );
    let brief = enabled(&project.0, "a.ts");
    assert!(
        brief.contains("Unknown=1@15:3 StaticCandidate=0 EstablishedUnderModel=2@5:3"),
        "{brief}"
    );
    assert!(!brief.contains("fix:"));
}

#[test]
fn hook_recipe_other_file() {
    let extra = policy()
        .split("[[guard]]")
        .next()
        .unwrap()
        .replace("a.ts", "b.ts")
        .replace("schema_version = 0", "");
    let project = Project::new(
        "a.ts",
        &source().replace("save(other)", "save(item)"),
        &format!("{}{extra}", policy()),
    );
    fs::write(project.0.join("b.ts"), source()).unwrap();
    assert!(!enabled(&project.0, "a.ts").contains("fix:"));
    assert!(enabled(&project.0, "b.ts").ends_with(&FIX.replace("a.ts", "b.ts")));
}

#[cfg(unix)]
#[test]
fn hook_recipe_text_is_data() {
    let file = "a\r\n\u{85}\u{2028}\u{2029}\u{202e}\".ts";
    let action = "save\r\n\u{85}\u{2028}\u{2029}\u{202e}\"\\";
    let policy = policy().replace("\"a.ts\"", &json!(file).to_string());
    let project = Project::new(file, &source(), &policy);
    let brief = enabled(&project.0, file);
    assert_eq!(brief.lines().count(), 2);
    assert_eq!(
        brief.lines().nth(1).unwrap(),
        FIX.replace("a.ts", "a\\r\\n\\u0085\\u2028\\u2029\\u202e\\\".ts")
    );
    fs::write(project.0.join("bad\\path.ts"), source()).unwrap();
    let out = hook(&project.0, "bad\\path.ts", Some(OsStr::new("1")));
    assert!(out.stdout.is_empty());
    assert!(!out.stderr.is_empty());
    let invalid = policy.replace("action = \"save\"", &format!("action = {}", json!(action)));
    let invalid = Project::new(file, &source(), &invalid);
    let out = hook(&invalid.0, file, Some(OsStr::new("1")));
    assert!(out.stdout.is_empty());
    assert_eq!(out.stderr, b"veryn: no advisory available for this file\n");
}

#[test]
fn hook_recipe_label_counts_escaped_bytes() {
    let advisory = "veryn. (advisory, not a review): ";
    let counts = COUNTS
        .strip_prefix(advisory)
        .unwrap()
        .strip_suffix(" \"a.ts\"")
        .unwrap();
    let prefix = format!("{}/", "d".repeat(140));
    let padding = "x".repeat(400 - counts.len() - prefix.len() - " \"abc.ts\"".len());
    let plain = format!("{prefix}{padding}abc.ts");
    let bidi = format!("{prefix}{padding}\u{202e}.ts");
    assert_eq!(plain.len(), bidi.len());
    let labeled = format!("{counts} \"{plain}\"");
    assert_eq!(labeled.len(), 400);
    for (file, expected) in [(&plain, labeled.as_str()), (&bidi, counts)] {
        let project = Project::new(file, &source(), &policy().replace("a.ts", file));
        let brief = enabled(&project.0, file);
        assert_eq!(
            brief.lines().next().unwrap(),
            format!("{advisory}{expected}")
        );
    }
}

#[test]
fn hook_recipe_cap() {
    let calls = ["save(other);"; 5].join("\n  ");
    let project = Project::new("a.ts", &source().replace("save(other);", &calls), &policy());
    let brief = enabled(&project.0, "a.ts");
    assert_eq!(
        brief.lines().skip(1).collect::<Vec<_>>(),
        [
            FIX,
            &FIX.replace(":5:", ":6:"),
            &FIX.replace(":5:", ":7:"),
            "(+2 more fix recipes not shown)"
        ]
    );
    let long = policy().replace(
        "action = \"save\"",
        &format!("action = \"{}\"", "x".repeat(400)),
    );
    let project = Project::new("a.ts", &source(), &long);
    let brief = enabled(&project.0, "a.ts");
    assert!(!brief.contains("fix:"));
    assert!(brief.contains("more fix recipes not shown)"));
}

#[test]
fn hook_recipe_deterministic() {
    let run = || hook(Path::new(BASIC), "a.ts", Some(OsStr::new("1"))).stdout;
    let first = run();
    assert!(!first.is_empty());
    assert_eq!(first, run());
}

#[test]
fn hook_recipe_bad_value() {
    let unavailable = |file, value: &OsStr| {
        let out = hook(Path::new(BASIC), file, Some(value));
        assert!(out.stdout.is_empty());
        assert_eq!(out.stderr, b"veryn: no advisory available for this file\n");
    };
    unavailable("a.ts", OsStr::new("true"));
    unavailable("a.ts", OsStr::new(""));
    unavailable("b.ts", OsStr::new("true"));
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        unavailable("a.ts", OsStr::from_bytes(&[0xff]));
    }
}

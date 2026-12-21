use serde_json::Value;
use std::{
    collections::BTreeSet,
    fs,
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicUsize, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use veryn_verify::policy::{self, PolicyError};

const SOURCE: &str = include_str!("../../veryn-verify/src/policy/mod.rs");
const VERSION: &str = "schema_version=0\n";
const CALL: &str = "callee={import='m',name='f'}";

struct Project(PathBuf);

impl Project {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "policy-errors-{}-{nonce}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("index.ts"), "export const n = 1;\n").unwrap();
        Self(dir)
    }

    fn run(&self) -> Output {
        Command::new(env!("CARGO_BIN_EXE_veryn"))
            .current_dir(&self.0)
            .args(["analyze", ".", "--format", "json"])
            .output()
            .unwrap()
    }

    fn write(&self, bytes: impl AsRef<[u8]>) {
        fs::write(self.0.join("policy.toml"), bytes).unwrap();
    }

    fn rejected(&self, expected: &str, syntax: bool) -> String {
        let out = self.run();
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        assert!(out.stdout.is_empty(), "{out:?}");
        let message = String::from_utf8(out.stderr).unwrap();
        if syntax {
            // The TOML library owns the excerpt and the explanation.
            assert!(
                message.starts_with(&format!("veryn: policy.toml: {expected}\n")),
                "{message}"
            );
        } else {
            assert_eq!(message, format!("veryn: policy.toml: {expected}\n"));
            assert_eq!(message.lines().count(), 1);
        }
        for debug in ["Some(", "PolicyError", "panicked at", "stack backtrace"] {
            assert!(!message.contains(debug), "{message}");
        }
        message
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn variants(source: &str) -> BTreeSet<&str> {
    let (_, body) = source.split_once("pub enum PolicyError {").unwrap();
    body.lines()
        .take_while(|line| *line != "}")
        .filter_map(|line| line.strip_prefix("    "))
        .filter(|line| line.starts_with(char::is_uppercase))
        .map(|line| line.split([' ', '{', '(', ',']).next().unwrap())
        .collect()
}

fn check_location(variant: &str, message: &str, section: &str, key: &str) {
    // These are known omissions, not optional fields. An improved message
    // must remove its entry here as well as update the expected text.
    let expected: &[&str] = match variant {
        "ImplicationCycle" => &["section", "index", "key"],
        "UnsupportedSchemaVersion" => &["section"],
        "MixedSinkForms" => &["key"],
        "DuplicateRule" => &["callee"],
        _ => &[],
    };
    let mut parts = vec![("file", "policy.toml")];
    if variant == "Syntax" {
        parts.extend([("line", section), ("column", key)]);
    } else {
        if let Some(index) = section.find('[') {
            parts.extend([("section", &section[..index]), ("index", &section[index..])]);
        } else if !section.is_empty() {
            parts.push(("section", section));
        }
        if !key.is_empty() {
            let label = if matches!(variant, "DuplicateRule" | "OverlappingCallee") {
                "callee"
            } else {
                "key"
            };
            parts.push((label, key));
        }
    }
    // The key `.to` also occurs inside the filename `policy.toml`.
    let missing = |text: &str| {
        let body = text.replace("policy.toml", "");
        // A nested key such as invalidated_by[0] cannot supply the section index.
        let path = body.replace(key, "");
        parts
            .iter()
            .filter_map(|&(label, needle)| {
                let source = match label {
                    "file" => text,
                    "index" => &path,
                    _ => &body,
                };
                (!source.contains(needle)).then_some(label)
            })
            .collect::<Vec<_>>()
    };
    let message = message.lines().next().unwrap();
    assert_eq!(missing(message), expected, "{variant}");
    // Keep other components intact even when one index occurs in two paths.
    let control = |omit: &str| {
        parts
            .iter()
            .filter_map(|&(label, needle)| (label != omit).then_some(needle))
            .collect::<Vec<_>>()
            .join(": ")
    };
    assert!(missing(&control("")).is_empty());
    for &(label, _) in &parts {
        assert_eq!(missing(&control(label)), [label], "{variant}");
    }
}

#[test]
fn every_policy_error_has_a_cli_case() {
    let project = Project::new();
    let mut covered = BTreeSet::new();
    macro_rules! case {
        ($variant:ident, $input:expr, $section:literal, $key:literal, $expected:literal $(,)?) => {{
            let name = stringify!($variant);
            assert!(covered.insert(name));
            let text = $input;
            let error = policy::parse(&text).err().expect(name);
            assert!(
                matches!(error, PolicyError::$variant { .. }),
                "{name}: {error}"
            );
            project.write(&text);
            let message = project.rejected($expected, name == "Syntax");
            check_location(name, &message, $section, $key);
        }};
    }
    let sink = format!("{VERSION}[[sink]]\n{CALL}\n");
    let explicit = format!("{sink}action='read'\nresource='arg:0'");
    let non_guard = format!("[[non_guard]]\n{CALL}");
    let predicate = format!("{VERSION}[[predicate]]\n");
    let entry = format!("{VERSION}[[entrypoint]]\nmatch.file='x'\n");
    let guard = format!("{VERSION}[[guard]]\n{CALL}\n");
    let implies =
        |from: &str, to: &str| format!("{VERSION}[[implies]]\nfrom=\"{from}\"\nto=\"{to}\"");

    case!(
        Syntax,
        String::from("schema_version="),
        "line 1",
        "column 16",
        "policy is not valid TOML: TOML parse error at line 1, column 16"
    );
    case!(
        UnsupportedSchemaVersion,
        String::from("schema_version=1"),
        "<root>",
        "schema_version",
        "unsupported schema_version 1; this analyzer reads schema_version 0"
    );
    case!(
        MixedSinkForms,
        format!("{sink}action='read'\nsql_arg=0"),
        "sink[0]",
        "sql_arg",
        "sink[0]: cannot mix explicit and SQL sink keys"
    );
    case!(
        UnknownKey,
        format!("{VERSION}[[guard]]\nx=1"),
        "guard[0]",
        "`x`",
        "guard[0]: unknown key `x`"
    );
    case!(
        MissingKey,
        format!("{VERSION}[[guard]]"),
        "guard[0]",
        "`callee`",
        "guard[0]: missing key `callee`"
    );
    case!(
        WrongType,
        format!("{predicate}name=1"),
        "predicate[0]",
        ".name",
        "predicate[0].name: expected string"
    );
    case!(
        UnknownVariant,
        format!("{predicate}name='P'\ninvalidated_by=['x']"),
        "predicate[0]",
        ".invalidated_by[0]",
        "predicate[0].invalidated_by[0]: unknown value `x`"
    );
    case!(
        IntegerOutOfRange,
        format!("{sink}sql_arg=-1"),
        "sink[0]",
        ".sql_arg",
        "sink[0].sql_arg: integer -1 is out of range (0 to 4294967295)"
    );
    case!(
        EmptyValue,
        format!("{predicate}name=''"),
        "predicate[0]",
        ".name",
        "predicate[0].name: must not be empty"
    );
    case!(
        InvalidName,
        format!("{predicate}name='?'"),
        "predicate[0]",
        ".name",
        "predicate[0].name: invalid name `?`"
    );
    case!(
        InvalidSinkKey,
        format!("{sink}sql_arg=0\nparams_from_arg=0"),
        "sink[0]",
        ".params_from_arg",
        "sink[0].params_from_arg: must be greater than sql_arg"
    );
    case!(
        MalformedRole,
        format!("{entry}match.export='f'\nprincipal='x'"),
        "entrypoint[0]",
        ".principal",
        "entrypoint[0].principal: malformed role `x`"
    );
    case!(
        PrincipalIdOutsidePrincipal,
        format!("{entry}match.export='f'\nprincipal='param:0.user'\nprincipal_id='param:0.id'"),
        "entrypoint[0]",
        ".principal_id",
        "entrypoint[0].principal_id: `param:0.id` must start with the principal `param:0.user`"
    );
    case!(
        MalformedAtom,
        format!("{VERSION}[[implies]]\nfrom='x'"),
        "implies[0]",
        ".from",
        "implies[0].from: malformed atom `x`"
    );
    case!(
        InvalidPath,
        format!("{VERSION}[[entrypoint]]\nmatch.file='..'"),
        "entrypoint[0]",
        ".match.file",
        "entrypoint[0].match.file: invalid repository path `..`: repository path has a '..' segment"
    );
    case!(
        ExactlyOneOf,
        entry,
        "entrypoint[0]",
        ".match",
        "entrypoint[0].match: needs exactly one of `export` and `symbol`"
    );
    case!(
        DuplicateEntry,
        format!("{predicate}name='P'\ninvalidated_by=['await','await']"),
        "predicate[0]",
        ".invalidated_by[1]",
        "predicate[0].invalidated_by[1]: `await` is listed twice"
    );
    case!(
        DuplicateRule,
        format!("{VERSION}{non_guard}\n{non_guard}"),
        "non_guard[1]",
        "callee",
        "non_guard[1] duplicates non_guard[0]"
    );
    case!(
        OverlappingCallee,
        format!("{explicit}\n{non_guard}"),
        "sink[0]",
        "import(\"m\").f",
        "sink[0] matches callee import(\"m\").f, already matched by non_guard[0]"
    );
    case!(
        ReturnRoleUnavailable,
        format!("{guard}kind='async_throws'\nestablishes={{pred='P',args=['ret']}}"),
        "guard[0]",
        ".establishes.args[0]",
        "guard[0].establishes.args[0]: role `ret` needs kind `returns_checked`, not `async_throws`"
    );
    case!(
        ReturnRoleMissing,
        format!("{guard}kind='returns_checked'\nestablishes={{pred='P',args=['arg:0']}}"),
        "guard[0]",
        ".establishes.args",
        "guard[0].establishes.args: a `returns_checked` guard must establish a fact about `ret`"
    );
    case!(
        RoleOutOfRange,
        format!("{explicit}\narity=0"),
        "sink[0]",
        ".resource",
        "sink[0].resource: role `arg:0` is out of range for arity 0"
    );
    case!(
        UndefinedPredicate,
        implies("P(x)", "InTx(x)"),
        "implies[0]",
        ".from",
        "implies[0].from: undefined predicate `P`"
    );
    case!(
        ArityMismatch,
        implies("Equal(x)", "InTx(x)"),
        "implies[0]",
        ".from",
        "implies[0].from: `Equal` takes 2 arguments, found 1"
    );
    case!(
        ActionNotConstant,
        implies("Allowed(x,x,x)", "InTx(x)"),
        "implies[0]",
        ".from",
        "implies[0].from: the action of `Allowed` must be a quoted constant"
    );
    case!(
        ConstantOutsideAction,
        implies("InTx('read')", "InTx(x)"),
        "implies[0]",
        ".from",
        "implies[0].from: constant in position 0, which is not an action position"
    );
    case!(
        UnboundVariable,
        implies("InTx(x)", "Authenticated(y)"),
        "implies[0]",
        ".to",
        "implies[0].to: variable `y` does not occur in `from`"
    );
    case!(
        ImplicationCycle,
        implies("InTx(x)", "InTx(x)"),
        "implies[0]",
        ".to",
        "implication cycle: InTx -> InTx"
    );
    assert_eq!(covered, variants(SOURCE));
}

#[test]
fn policy_encodings_and_file_types() {
    let project = Project::new();
    for text in [
        VERSION.to_owned(),
        VERSION.replace('\n', "\r\n"),
        format!("\u{feff}{VERSION}"),
    ] {
        project.write(text);
        let out = project.run();
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        assert!(out.stderr.is_empty());
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert!(report["inputs"]["policy_version"].is_string());
    }
    project.write("");
    let empty = project.rejected("<root>: missing key `schema_version`", false);
    check_location("Empty", &empty, "<root>", "schema_version");
    project.write([0xff]);
    let invalid = project.rejected("not valid UTF-8", false);
    check_location("Encoding", &invalid, "", "");

    let directory = Project::new();
    fs::create_dir(directory.0.join("policy.toml")).unwrap();
    let message = directory.rejected("not a regular file", false);
    check_location("Directory", &message, "", "");
}

#[cfg(unix)]
#[test]
fn policy_symlink_is_rejected_even_when_the_target_is_valid() {
    let project = Project::new();
    fs::write(project.0.join("real.toml"), VERSION).unwrap();
    std::os::unix::fs::symlink("real.toml", project.0.join("policy.toml")).unwrap();
    for (command, expected) in [
        (
            "analyze",
            "veryn: policy file: 'policy.toml' is a symlink\n",
        ),
        ("init", "veryn: policy.toml: is a symlink\n"),
        ("links", "veryn: policy.toml: is a symlink\n"),
    ] {
        let out = if command == "analyze" {
            project.run()
        } else {
            Command::new(env!("CARGO_BIN_EXE_veryn"))
                .current_dir(&project.0)
                .args([command, "."])
                .output()
                .unwrap()
        };
        assert_eq!(out.status.code(), Some(1), "{command}: {out:?}");
        assert!(out.stdout.is_empty(), "{command}: {out:?}");
        assert_eq!(out.stderr, expected.as_bytes(), "{command}");
        let message = std::str::from_utf8(&out.stderr).unwrap();
        assert_eq!(message.lines().count(), 1);
        for debug in ["Some(", "PolicyError", "panicked at", "stack backtrace"] {
            assert!(!message.contains(debug), "{message}");
        }
        check_location("Symlink", message, "", "");
    }
}

#[test]
fn init_rejects_invalid_policy_before_creating_or_replacing_a_draft() {
    for existing in [false, true] {
        let project = Project::new();
        project.write("schema_version=1");
        let draft = project.0.join("policy.draft.toml");
        if existing {
            fs::write(&draft, "keep me").unwrap();
        }
        for flag in [None, Some("--print"), Some("--force")] {
            let out = Command::new(env!("CARGO_BIN_EXE_veryn"))
                .current_dir(&project.0)
                .args(["init", "."])
                .args(flag)
                .output()
                .unwrap();
            assert_eq!(out.status.code(), Some(1), "{out:?}");
            assert!(out.stdout.is_empty());
            assert_eq!(out.stderr, b"veryn: policy.toml: unsupported schema_version 1; this analyzer reads schema_version 0\n");
            if existing {
                assert_eq!(fs::read(&draft).unwrap(), b"keep me");
            } else {
                assert!(!draft.try_exists().unwrap());
            }
        }
    }
}

#[test]
fn capture_errors_name_the_policy_for_each_command() {
    let project = Project::new();
    project.write([0xff]);
    for command in ["init", "links"] {
        let out = Command::new(env!("CARGO_BIN_EXE_veryn"))
            .current_dir(&project.0)
            .args([command, "."])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        assert!(out.stdout.is_empty());
        assert_eq!(out.stderr, b"veryn: policy.toml: not valid UTF-8\n");
    }
}

#[test]
fn policy_prefix_is_not_duplicated() {
    let project = Project::new();
    let malformed = "schema_version = ]\n";
    let detail = "policy is not valid TOML: TOML parse error at line 1, column 18\n  |\n1 | schema_version = ]\n  |                  ^\nmissing array opening, expected `[`";
    let err = veryn_verify::cold::Error::from(policy::parse(malformed).unwrap_err());
    assert_eq!(err.to_string(), format!("policy.toml: {detail}"));
    let good = "valid";
    let bad = "broken";
    for (side, text) in [(good, VERSION), (bad, malformed)] {
        let dir = project.0.join(side);
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("policy.toml"), text).unwrap();
    }
    let path = PathBuf::from(bad).join("policy.toml");
    for (args, name) in [
        (&["analyze", bad][..], "policy.toml"),
        (&["diff", bad, good], path.to_str().unwrap()),
        (&["diff", good, bad], path.to_str().unwrap()),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_veryn"))
            .current_dir(&project.0)
            .args(args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert!(out.stdout.is_empty());
        assert_eq!(
            out.stderr,
            format!("veryn: {name}: {detail}\n").as_bytes(),
            "{args:?}"
        );
    }
}

#[test]
fn diff_names_the_first_broken_policy() {
    let project = Project::new();
    let base = "base tree";
    let head = "head tree";
    for side in [base, head] {
        fs::create_dir(project.0.join(side)).unwrap();
    }
    let write =
        |side: &str, text: &str| fs::write(project.0.join(side).join("policy.toml"), text).unwrap();
    let check = |left, right, side: &str, reason: &str| {
        let out = Command::new(env!("CARGO_BIN_EXE_veryn"))
            .current_dir(&project.0)
            .args(["diff", left, right])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        assert!(out.stdout.is_empty());
        let path = PathBuf::from(side).join("policy.toml");
        assert_eq!(
            out.stderr,
            format!("veryn: {}: {reason}\n", path.display()).as_bytes()
        );
    };
    let reason = "unsupported schema_version 1; this analyzer reads schema_version 0";
    write(head, "schema_version=1");
    check(base, head, head, reason);
    write(base, "");
    check(base, head, base, "<root>: missing key `schema_version`");
    check(head, base, head, reason);
    write(head, VERSION);
    check(base, head, base, "<root>: missing key `schema_version`");
    write(base, VERSION);
    fs::write(project.0.join(head).join("policy.toml"), [0xff]).unwrap();
    check(base, head, head, "not valid UTF-8");
}

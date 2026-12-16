#[path = "support/guide.rs"]
mod guide;

use guide::paragraphs;
use std::{
    collections::BTreeMap,
    fs,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};

const GUIDE: &str = include_str!("../../../docs/init.md");
const SOURCE: &str = include_str!("../src/init.rs");

fn temp() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    loop {
        let path = std::env::temp_dir().join(format!(
            "init-guide-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        match fs::create_dir(&path) {
            Ok(()) => return path,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => panic!("{e}"),
        }
    }
}

fn between<'a>(text: &'a str, start: &str, end: &str) -> Result<&'a str, String> {
    text.split_once(start)
        .and_then(|(_, tail)| tail.split_once(end))
        .map(|(value, _)| value)
        .ok_or_else(|| format!("missing {start} ... {end}"))
}

fn names(text: &str) -> Vec<&str> {
    text.split('`').skip(1).step_by(2).collect()
}

fn check(guide: &str) -> Result<(), String> {
    let text = paragraphs(guide, "How a proposal is chosen").join(" ");
    for (kind, constant) in [("Guard", "GUARD_WORDS"), ("Sink", "SINK_WORDS")] {
        let label = format!("- {kind} words, in this order: ");
        if text.matches(&label).count() != 1 {
            return Err(format!("missing or duplicate {kind} list"));
        }
        let words = names(between(&text, &label, ".")?);
        let declaration = between(SOURCE, &format!("const {constant}:"), "];")?;
        let actual: Vec<_> = declaration.split('"').skip(1).step_by(2).collect();
        if words != actual {
            return Err(format!("{kind} lexicon: {words:?} vs {actual:?}"));
        }
    }
    let matches = names(between(&text, "So ", " match `")?);
    let misses = names(between(&text, "`; ", " do not.")?);
    let priority = between(&text, "never a sink proposal, so `", "` is a guard.")?;
    let predicates = names(between(
        &text,
        "first letter uppercased: ",
        "`. An exported",
    )?);
    if matches.len() + misses.len() != 7 {
        return Err("boundary examples".into());
    }
    if predicates.len() != 10 || text.matches("` gives `").count() != 5 {
        return Err("predicate examples".into());
    }
    let mut guards: Vec<_> = matches.clone();
    guards.push(priority);
    guards.extend(predicates.iter().step_by(2).copied());
    let mut imports = guards.clone();
    imports.extend(&misses);
    let definitions = imports
        .iter()
        .map(|name| format!("export function {name}() {{}}\n"))
        .collect::<String>();
    let calls = imports
        .iter()
        .map(|name| format!("{name}();\n"))
        .collect::<String>();
    let method = between(&text, "one member of it (`", "`, but not")?;
    let deep = between(&text, "`, but not `", "`)")?;
    let optional = between(&text, "optional chaining (`", "`)")?;
    let computed = between(&text, "computed calls (`", "`)")?;
    let new = between(&text, "construction (`", "`)")?.replace("X()", "query()");
    for phrase in [
        "Guard words are checked first.",
        "The match is case-sensitive.",
        "does not pass spread arguments",
        "Calls to local functions",
        "give no proposal",
        "An exported function is proposed as an entrypoint when it calls at least one proposed sink.",
        "An exported function that only calls guards is not proposed.",
        "A default export is skipped and counted at the end of the draft",
    ] {
        if !text.contains(phrase) {
            return Err(format!("missing rule: {phrase}"));
        }
    }
    let dir = temp();
    fs::write(dir.join("auth.ts"), definitions).unwrap();
    fs::write(
        dir.join("db.ts"),
        "export function query() {}\nexport const db = { query() {}, raw: { query() {} } };\n",
    )
    .unwrap();
    let source = format!(
        r#"import {{ {} }} from "./auth";
import * as auth from "./auth";
import {{ db, query }} from "./db";
function requireLocal() {{}}
export function onlyGuards() {{ {calls} }}
export function handler() {{ {method}(); }}
export function excluded(obj, name, args) {{
  {new}; requireLocal(); {optional}; {computed}; {deep}(); query(...args);
}}
export default function () {{ {method}(); }}
"#,
        imports.join(", ")
    );
    fs::write(dir.join("app.ts"), source).unwrap();
    let options = paragraphs(guide, "What init does").join(" ");
    let print = between(&options, "With `", "` it writes the draft")?;
    if print != "--print" {
        return Err("print flag".into());
    }
    let output = Command::new(env!("CARGO_BIN_EXE_veryn"))
        .current_dir(&dir)
        .args(["init", ".", print])
        .output()
        .unwrap();
    if !output.status.success() {
        return Err(format!("init: {}", String::from_utf8_lossy(&output.stderr)));
    }
    let draft = String::from_utf8(output.stdout).unwrap();
    let mut actual = BTreeMap::new();
    let mut sinks = Vec::new();
    let mut entries = Vec::new();
    for block in draft.split("\n\n") {
        if block.contains("# [[guard]]") {
            let name = between(block, "name = \"", "\"")?;
            let pred = between(block, "pred = \"", "\"")?;
            if !block.contains("1 call site,") || actual.insert(name, pred).is_some() {
                return Err(format!("unexpected guard calls for {name}"));
            }
        } else if block.contains("# [[sink]]") {
            if !block.contains("2 call sites,") {
                return Err("unexpected sink calls".into());
            }
            sinks.push(format!(
                "{}.{}",
                between(block, "name = \"", "\"")?,
                between(block, "method = \"", "\"")?
            ));
        } else if block.contains("# [[entrypoint]]") {
            entries.push(between(block, "export = \"", "\"")?);
        }
    }
    guards.sort_unstable();
    if actual.keys().copied().collect::<Vec<_>>() != guards
        || misses.iter().any(|n| actual.contains_key(n))
    {
        return Err(format!("boundary guards: {actual:?} vs {guards:?}"));
    }
    for pair in predicates.as_chunks::<2>().0 {
        if actual[pair[0]] != pair[1] {
            return Err(format!("predicate for {}", pair[0]));
        }
    }
    if sinks != [method]
        || entries != ["handler"]
        || !draft.ends_with("# Default exports skipped: 1\n")
    {
        return Err(format!("sinks or entrypoints: {sinks:?}, {entries:?}"));
    }
    Ok(())
}

#[test]
fn proposals_follow_the_guide() {
    check(GUIDE).unwrap();
    let guide = GUIDE.replace("\r\n", "\n");
    check(&guide.replace('\n', "\r\n")).unwrap();
}

#[test]
fn rejects_incorrect_examples() {
    // The markers below use LF, so the variants start from LF text.
    let guide = GUIDE.replace("\r\n", "\n");
    for (changed, reason) in [
        (
            guide.replace("`require`, `ensure`", "`ensure`, `require`"),
            "Guard lexicon",
        ),
        (guide.replace("`execute`, ", ""), "Sink lexicon"),
        (
            guide.replace("`write`.", "`write`, `extra`."),
            "Sink lexicon",
        ),
        (
            guide.replace(
                "`check` match `check`; `checkout`,",
                "`check`, `checkout` match `check`;",
            ),
            "boundary guards",
        ),
        (
            guide.replace("`Admin`", "`admin`"),
            "predicate for require_admin",
        ),
        (
            guide.replace(
                "Guard words are checked first",
                "Sink words are checked first",
            ),
            "missing rule: Guard words",
        ),
        (
            guide.replace(
                "The match is case-sensitive",
                "The match is case-insensitive",
            ),
            "missing rule: The match",
        ),
    ] {
        let error = check(&changed).unwrap_err();
        assert!(error.contains(reason), "{reason}: {error}");
    }
}

#[test]
fn lists_must_be_visible_in_the_proposal_section() {
    // The markers below use LF, so the variants start from LF text.
    let guide = GUIDE.replace("\r\n", "\n");
    let start = guide.find("- Guard words").unwrap();
    let end = start + guide[start..].find("\n\n").unwrap();
    let lists = &guide[start..end];
    for hidden in [
        format!("<!--\n{lists}\n-->"),
        format!("    {}", lists.replace('\n', "\n    ")),
        format!("````\n```\n{lists}\n````"),
        format!("# Other\n\n{lists}"),
        format!("## Other\n\n{lists}"),
        format!("Other\n===\n\n{lists}"),
        format!("Other\n---\n\n{lists}"),
    ] {
        let error = check(&guide.replace(lists, &hidden)).unwrap_err();
        assert!(error.contains("missing or duplicate Guard"), "{error}");
    }
}

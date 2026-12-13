//! The front-page demo in README.md must match a real run. The demo output
//! block is compared byte for byte with `veryn diff` on the two fixtures, the
//! source diff block is checked against the fixture files, and the README's
//! wording is held to the claims rules. Every command runs from the workspace
//! root so the README paths stay repo-relative.
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

const BASE: &str = "fixtures/ts/f03_alt_branch_join";
const HEAD: &str = "fixtures/ts/f03_twin";
const FILE: &str = "src/workspace.ts";
const DEMO_COMMAND: &str = "veryn diff fixtures/ts/f03_alt_branch_join fixtures/ts/f03_twin";
const DOCUMENTED_EXIT: i32 = 3;
const NOT_A_PROOF: &str = "comparison of two cold analyses, not a relational proof";
const GLOSSARY: &str = "veryn. never calls code safe, secure, verified or proven; it reports what one analysis, under one policy and one model, could establish.";
const FORBIDDEN: [&str; 4] = ["safe", "secure", "verified", "proven"];
const CANDIDATE_CAVEAT: &str = "A `StaticCandidate` is a candidate for review, not a confirmed defect: the model may be missing a fact that the real program has, and veryn. did not run the code.";
const OVERCLAIM: &str = "concrete path";
const FETCH: &str = "cargo +1.100.1 fetch --locked";
const SUBCOMMANDS: [&str; 3] = ["analyze", "diff", "init"];
const MATRIX_BEGIN: &str = "<!-- veryn:matrix:begin -->\n";
const MATRIX_END: &str = "<!-- veryn:matrix:end -->";
const MATRIX_TEXT: &str = "Generated from conformance runs; no language is promoted yet.\n";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn readme() -> String {
    fs::read_to_string(root().join("README.md")).unwrap()
}

/// The text between `<!-- veryn:demo:<name>:begin -->` and its end marker.
/// Each marker must occur exactly once, begin before end.
fn region<'a>(text: &'a str, name: &str) -> Result<&'a str, String> {
    let begin = format!("<!-- veryn:demo:{name}:begin -->\n");
    let end = format!("<!-- veryn:demo:{name}:end -->");
    for marker in [&begin, &end] {
        let count = text.matches(marker.as_str()).count();
        if count != 1 {
            return Err(format!("marker {marker:?} occurs {count} times"));
        }
    }
    let start = text.find(&begin).unwrap() + begin.len();
    let stop = text.find(&end).unwrap();
    if stop < start {
        return Err(format!("{name}: end marker before begin marker"));
    }
    Ok(&text[start..stop])
}

/// The body of the single fenced block with this info string in `region`,
/// including its final newline, plus the region text left after the block.
fn fenced<'a>(region: &'a str, info: &str) -> Result<(&'a str, &'a str), String> {
    let open = format!("```{info}\n");
    if !region.starts_with(&open) {
        return Err(format!("region does not start with {open:?}"));
    }
    let body_start = open.len();
    let close = region[body_start..]
        .find("\n```\n")
        .ok_or_else(|| "unterminated fenced block".to_string())?;
    let body = &region[body_start..body_start + close + 1];
    let rest = &region[body_start + close + 5..];
    if rest.contains("```") {
        return Err("more than one fenced block in the region".into());
    }
    Ok((body, rest))
}

/// The output block and the documented exit status of the demo.
fn demo_expectation(text: &str) -> Result<(String, i32), String> {
    let (body, rest) = fenced(region(text, "diff")?, "text")?;
    let rest = rest.trim();
    let exit = rest
        .strip_prefix("Exit status: `")
        .and_then(|r| r.strip_suffix('`'))
        .ok_or_else(|| format!("expected only the exit status line after the block, got {rest:?}"))?
        .parse::<i32>()
        .map_err(|e| e.to_string())?;
    let command = format!("```sh\n{DEMO_COMMAND}\n```\n\n<!-- veryn:demo:diff:begin -->");
    if !text.contains(&command) {
        return Err("the demo command block does not directly precede the output".into());
    }
    Ok((body.to_string(), exit))
}

/// One tagged line of a unified diff: ' ', '-' or '+'.
type Tagged = (char, String);

/// A minimal line diff by longest common subsequence. Within each changed
/// run, removed lines come before added lines, as in `git diff`.
fn line_diff(base: &[&str], head: &[&str]) -> Vec<Tagged> {
    let (n, m) = (base.len(), head.len());
    let mut lcs = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if base[i] == head[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    let (mut removed, mut added) = (Vec::new(), Vec::new());
    let flush = |out: &mut Vec<Tagged>, removed: &mut Vec<Tagged>, added: &mut Vec<Tagged>| {
        out.append(removed);
        out.append(added);
    };
    while i < n || j < m {
        if i < n && j < m && base[i] == head[j] {
            flush(&mut out, &mut removed, &mut added);
            out.push((' ', base[i].to_string()));
            i += 1;
            j += 1;
        } else if j < m && (i == n || lcs[i][j + 1] >= lcs[i + 1][j]) {
            added.push(('+', head[j].to_string()));
            j += 1;
        } else {
            removed.push(('-', base[i].to_string()));
            i += 1;
        }
    }
    flush(&mut out, &mut removed, &mut added);
    out
}

/// Checks the README source diff block against the two fixture files.
fn check_source(text: &str, base_src: &str, head_src: &str) -> Result<(), String> {
    let (body, rest) = fenced(region(text, "source")?, "diff")?;
    if !rest.trim().is_empty() {
        return Err(format!("unexpected text after the diff block: {rest:?}"));
    }
    let mut lines = body.lines();
    let want_old = format!("--- a/{BASE}/{FILE}");
    let want_new = format!("+++ b/{HEAD}/{FILE}");
    let old = lines.next().unwrap_or_default();
    let new = lines.next().unwrap_or_default();
    if old != want_old || new != want_new {
        return Err(format!("file headers {old:?} {new:?}"));
    }
    let base: Vec<&str> = base_src.lines().collect();
    let head: Vec<&str> = head_src.lines().collect();
    if !base_src.ends_with('\n') || !head_src.ends_with('\n') {
        return Err("fixture files must end with a newline".into());
    }
    // The fixture is short enough that one hunk covers the whole file.
    let hunk = format!("@@ -1,{} +1,{} @@", base.len(), head.len());
    let got_hunk = lines.next().unwrap_or_default();
    if got_hunk != hunk {
        return Err(format!("hunk header {got_hunk:?}, expected {hunk:?}"));
    }
    let mut shown = Vec::new();
    for line in lines {
        // An empty line is a blank context line; the diff tool's single
        // space prefix is dropped so the README has no trailing whitespace.
        if line.is_empty() {
            shown.push((' ', String::new()));
            continue;
        }
        let mut chars = line.chars();
        let tag = chars.next().ok_or("empty diff line without a tag")?;
        if !matches!(tag, ' ' | '-' | '+') {
            return Err(format!("unknown diff tag in {line:?}"));
        }
        shown.push((tag, chars.as_str().to_string()));
    }
    let rebuilt = |keep: char| -> String {
        shown
            .iter()
            .filter(|(t, _)| *t == ' ' || *t == keep)
            .map(|(_, l)| format!("{l}\n"))
            .collect()
    };
    if rebuilt('-') != base_src {
        return Err("the base side of the README diff differs from the base file".into());
    }
    if rebuilt('+') != head_src {
        return Err("the head side of the README diff differs from the head file".into());
    }
    let computed = line_diff(&base, &head);
    if shown != computed {
        return Err(format!(
            "changed lines differ from the computed diff:\nREADME   {shown:?}\ncomputed {computed:?}"
        ));
    }
    Ok(())
}

/// True when `word` occurs in `text` as a whole word, ignoring ASCII case.
fn has_word(text: &str, word: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    lower.match_indices(word).any(|(at, _)| {
        let before = at.checked_sub(1).map(|i| bytes[i]);
        let after = bytes.get(at + word.len()).copied();
        let boundary = |b: Option<u8>| b.is_none_or(|b| !b.is_ascii_alphanumeric() && b != b'_');
        boundary(before) && boundary(after)
    })
}

/// Commands in fenced `sh` blocks.
fn sh_commands(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut inside = false;
    for line in text.lines() {
        if !inside {
            inside = line == "```sh";
        } else if line == "```" {
            inside = false;
        } else if !line.trim().is_empty() && !line.trim_start().starts_with('#') {
            out.push(line.to_string());
        }
    }
    out
}

fn check_claims(text: &str) -> Result<(), String> {
    let glossary = text.matches(GLOSSARY).count();
    if glossary != 1 {
        return Err(format!("the glossary sentence occurs {glossary} times"));
    }
    let rest = text.replacen(GLOSSARY, "", 1);
    for word in FORBIDDEN {
        if has_word(&rest, word) {
            return Err(format!("{word:?} appears outside the glossary sentence"));
        }
    }
    if !text.contains(NOT_A_PROOF) {
        return Err("missing the not-a-relational-proof line".into());
    }
    if !text.contains(CANDIDATE_CAVEAT) {
        return Err("missing the StaticCandidate caveat sentence".into());
    }
    if text.contains(OVERCLAIM) {
        return Err(format!(
            "{OVERCLAIM:?} overclaims what a StaticCandidate is"
        ));
    }
    let commands = sh_commands(text);
    if commands.is_empty() {
        return Err("no sh commands found".into());
    }
    // An offline build only works after the locked dependencies are fetched.
    let first_offline = commands
        .iter()
        .position(|c| c.split_whitespace().any(|w| w == "--offline"))
        .ok_or("no sh command uses --offline")?;
    if !commands[..first_offline].iter().any(|c| c == FETCH) {
        return Err(format!(
            "the first --offline command is not preceded by {FETCH:?}"
        ));
    }
    for command in commands {
        let mut words = command.split_whitespace();
        let ok = match words.next() {
            Some("cargo") => true,
            Some("veryn") => words.next().is_some_and(|s| SUBCOMMANDS.contains(&s)),
            _ => false,
        };
        if !ok {
            return Err(format!(
                "sh command with an unknown subcommand: {command:?}"
            ));
        }
    }
    let begin = text
        .find(MATRIX_BEGIN)
        .ok_or("missing matrix begin marker")?;
    let inner = &text[begin + MATRIX_BEGIN.len()..];
    let end = inner.find(MATRIX_END).ok_or("missing matrix end marker")?;
    if &inner[..end] != MATRIX_TEXT {
        return Err(format!("matrix region holds {:?}", &inner[..end]));
    }
    if text.matches("<!-- veryn:matrix:").count() != 2 {
        return Err("matrix markers must occur exactly once each".into());
    }
    Ok(())
}

fn fixture_file(dir: &str) -> String {
    fs::read_to_string(root().join(dir).join(FILE)).unwrap()
}

#[test]
fn readme_demo_output() {
    let text = readme();
    let (expected, documented) = demo_expectation(&text).unwrap();
    assert_eq!(documented, DOCUMENTED_EXIT);
    let args: Vec<&str> = DEMO_COMMAND.split(' ').skip(1).collect();
    let out = Command::new(env!("CARGO_BIN_EXE_veryn"))
        .args(&args)
        .current_dir(root())
        .output()
        .unwrap();
    assert!(
        out.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        expected,
        "README demo output drifted from a real run"
    );
    assert_eq!(out.status.code(), Some(documented));
}

#[test]
fn readme_demo_source() {
    check_source(&readme(), &fixture_file(BASE), &fixture_file(HEAD)).unwrap();
}

#[test]
fn readme_claims() {
    check_claims(&readme()).unwrap();
}

/// Every checker above rejects drift. Each case changes the real README or
/// fixture text in memory in one way and must fail; the unchanged control
/// passes.
#[test]
fn readme_checks_reject_drift() {
    let text = readme();
    let (base, head) = (fixture_file(BASE), fixture_file(HEAD));
    assert!(check_source(&text, &base, &head).is_ok());
    assert!(check_claims(&text).is_ok());
    assert!(demo_expectation(&text).is_ok());

    // Output block: one changed byte, a wrong exit status, a duplicated marker,
    // a missing command block.
    let lost = "lost src/workspace.ts:9:9";
    let (expected, _) = demo_expectation(&text).unwrap();
    let bent = text.replacen(lost, "lost src/workspace.ts:9:8", 1);
    assert_ne!(demo_expectation(&bent).unwrap().0, expected);
    let bent = text.replacen("Exit status: `3`", "Exit status: `0`", 1);
    assert_eq!(demo_expectation(&bent).unwrap().1, 0);
    let bent = text.replacen("Exit status: `3`", "Exit status: `3` (clean)", 1);
    assert!(demo_expectation(&bent).is_err());
    let bent = format!("{text}\n<!-- veryn:demo:diff:end -->\n");
    assert!(demo_expectation(&bent).is_err());
    let bent = text.replacen(
        DEMO_COMMAND,
        "veryn diff fixtures/ts/f03_twin fixtures/ts/f03_twin",
        1,
    );
    assert!(demo_expectation(&bent).is_err());

    // Source block: a changed character, swapped -/+ order, a missing line,
    // wrong headers, a different fixture.
    let swap = "-  else            { await requireWorkspaceAdmin(user, ws); }\n+  else            { await requireLogin(user); }\n";
    assert!(text.contains(swap));
    let cases = [
        text.replacen("+  else            { await requireLogin(user); }", "+  else            { await requireLogin(user) }", 1),
        text.replacen(swap, "+  else            { await requireLogin(user); }\n-  else            { await requireWorkspaceAdmin(user, ws); }\n", 1),
        text.replacen(" import { db } from \"./db\";\n", "", 1),
        text.replacen("+++ b/fixtures/ts/f03_twin/", "+++ b/fixtures/ts/f03_alt_branch_join/", 1),
        text.replacen("@@ -1,10 +1,10 @@", "@@ -1,10 +1,11 @@", 1),
        text.replacen(" import { db } from \"./db\";\n\n", " import { db } from \"./db\";\n\t\n", 1),
        text.replacen(" import { db } from \"./db\";\n\n", " import { db } from \"./db\";\nx\n", 1),
        text.replacen(" import { db } from \"./db\";\n\n", " import { db } from \"./db\";\n\n\n", 1),
    ];
    for (i, bent) in cases.iter().enumerate() {
        assert_ne!(bent, &text, "case {i} did not apply");
        assert!(check_source(bent, &base, &head).is_err(), "source case {i}");
    }
    assert!(check_source(&text, &base, &base).is_err());
    let edited_head = head.replacen("requireLogin(user)", "requireLogin(user, ws)", 1);
    assert!(check_source(&text, &base, &edited_head).is_err());

    // Claims: forbidden words in any case, a second glossary sentence, the
    // missing proof line, unknown or unsupported commands, a hand-written
    // matrix row. A word that only contains a forbidden word is allowed.
    let section = "## Honest limits\n";
    assert!(text.contains(section));
    for word in ["safe", "Secure", "VERIFIED", "proven"] {
        let bent = text.replacen(section, &format!("{section}\nThe demo is {word}.\n"), 1);
        assert!(check_claims(&bent).is_err(), "{word}");
    }
    let bent = text.replacen(
        section,
        &format!("{section}\nAn unverified, unsafe guess.\n"),
        1,
    );
    assert!(check_claims(&bent).is_ok());
    let bent = format!("{text}\n{GLOSSARY}\n");
    assert!(check_claims(&bent).is_err());
    let bent = text.replace(NOT_A_PROOF, "comparison of two cold analyses");
    assert!(check_claims(&bent).is_err());
    for command in [
        "veryn hooks init claude",
        "veryn record",
        "\"$binary\" analyze fixtures/universal/mixed",
        "veryn",
        "rm -rf target",
    ] {
        let bent = text.replacen(
            "```sh\nveryn analyze <dir>\n",
            &format!("```sh\n{command}\n"),
            1,
        );
        assert_ne!(bent, text);
        assert!(check_claims(&bent).is_err(), "{command}");
    }
    // A misspelled subcommand in the starter-policy block.
    let init_line = "```sh\nveryn init <dir>\n```";
    assert!(text.contains(init_line));
    let bent = text.replacen(init_line, "```sh\nveryn initialize <dir>\n```", 1);
    assert!(check_claims(&bent).is_err(), "veryn initialize");
    // The StaticCandidate caveat, the overclaiming wording and the fetch
    // before the first offline build.
    let bent = text.replacen(CANDIDATE_CAVEAT, "", 1);
    assert_ne!(bent, text);
    assert!(check_claims(&bent).is_err());
    let candidate = "found a path, within its model, on which no step establishes";
    assert!(text.contains(candidate));
    let bent = text.replacen(
        candidate,
        "found a concrete path on which no step establishes",
        1,
    );
    assert!(check_claims(&bent).is_err());
    let fetch_line = format!("{FETCH}\n");
    assert!(text.contains(&fetch_line));
    let bent = text.replacen(&fetch_line, "", 1);
    assert!(check_claims(&bent).is_err());
    let build = "cargo +1.100.1 build --offline --locked -p veryn-cli --bin veryn\n";
    let bent =
        text.replacen(&fetch_line, "", 1)
            .replacen(build, &format!("{build}{fetch_line}"), 1);
    assert_ne!(bent, text);
    assert!(
        check_claims(&bent).is_err(),
        "fetch after the offline build"
    );
    let bent = text.replacen(
        MATRIX_TEXT,
        &format!("{MATRIX_TEXT}| typescript | yes |\n"),
        1,
    );
    assert!(check_claims(&bent).is_err());
}

fn run_bare(arg: &str) -> (Option<i32>, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_veryn"))
        .arg(arg)
        .current_dir(root())
        .output()
        .unwrap();
    (out.status.code(), String::from_utf8(out.stderr).unwrap())
}

/// Every subcommand the README may name exists in the real binary: run with
/// no directory, it exits 64 with its own usage line. A subcommand that does
/// not exist gets the general usage, which has no line for it.
#[test]
fn readme_subcommands_exist() {
    let (unknown_code, unknown_err) = run_bare("record");
    assert_eq!(unknown_code, Some(64), "{unknown_err}");
    assert!(
        !unknown_err.contains("usage: veryn record"),
        "{unknown_err}"
    );
    for s in SUBCOMMANDS {
        let (code, err) = run_bare(s);
        assert_eq!(code, Some(64), "{s}: {err}");
        assert!(err.contains(&format!("usage: veryn {s}")), "{s}: {err}");
        // `analyze` with no directory prints the general usage, which lists
        // every subcommand, so only the others can be told apart from an
        // unknown subcommand by their output.
        if s != "analyze" {
            assert_ne!(err, unknown_err, "{s} fell through to the general usage");
        }
    }
    let text = readme();
    assert!(
        sh_commands(&text).iter().any(|c| c == "veryn init <dir>"),
        "README has no `veryn init <dir>` line in an sh block"
    );
    assert!(!text.contains("a `veryn init` command that helps write a first policy"));
}

#[test]
fn line_diff_matches_unified_order() {
    let tagged = |v: &[(char, &str)]| -> Vec<Tagged> {
        v.iter().map(|(t, l)| (*t, l.to_string())).collect()
    };
    assert_eq!(
        line_diff(&["a", "b", "c"], &["a", "x", "c"]),
        tagged(&[(' ', "a"), ('-', "b"), ('+', "x"), (' ', "c")])
    );
    assert_eq!(
        line_diff(&["a", "b"], &["a", "b", "c"]),
        tagged(&[(' ', "a"), (' ', "b"), ('+', "c")])
    );
    assert_eq!(line_diff(&["a"], &[]), tagged(&[('-', "a")]));
    assert_eq!(line_diff(&[], &[]), Vec::<Tagged>::new());
}

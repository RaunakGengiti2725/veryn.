//! A comparison shows a lost check only where one was confirmed before. A write that already
//! looked missing keeps its state whatever happens to it, and its check can stand in any file.
//! So it is no pass as soon as one file differs, and every form has to say so.
use super::Work;
use serde_json::{Value, json};
use std::{fs, os::unix::fs::PermissionsExt};

const GUARD: &str = "    await requireWorkspaceAdmin(user, ws);\n";
const FILE: &str = "src/workspace.ts";
const PLACE: &str = "src/workspace.ts:12:9";
const MAP: &str = "  map  .git/veryn/map.html   (veryn open)\n";
const OLD: &str = "already looked missing before this change";
const WORSE: &str = "veryn cannot say if the change made it worse";
const NO_CHECK: &str = "had no established check before this change either. veryn cannot say if the change removed one.";

/// `main` holds a write with a finding: one path leaves the block before the check.
fn old(extra: impl FnOnce(&Work)) -> Work {
    Work::new(|w| {
        w.fixture("label_exit_twin", FILE);
        extra(w);
    })
}

fn edit(w: &Work, file: &str, from: &str, to: &str) {
    let text = fs::read_to_string(w.at(file)).unwrap();
    assert_eq!(text.matches(from).count(), 1, "{file}: {text}");
    w.write(file, text.replace(from, to));
}

fn text(w: &Work, args: &[&str], code: i32) -> String {
    let out = w.veryn(args);
    assert_eq!(out.status.code(), Some(code), "{args:?}: {out:?}");
    assert!(out.stderr.is_empty(), "{args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap()
}

fn agent_line(file: &str) -> String {
    format!(" The write in {file:?} {NO_CHECK}")
}

fn places(doc: &Value) -> Vec<&str> {
    let writes = doc["not_judged"].as_array().map_or(&[][..], Vec::as_slice);
    writes.iter().map(|w| w["at"].as_str().unwrap()).collect()
}

/// What is missing if every form has to say that nobody judged the write at `place`.
fn silent_forms(w: &Work, file: &str, place: &str) -> Vec<String> {
    let mut wrong = Vec::new();
    for args in [&["--json"][..], &["check", "--json"]] {
        let (code, doc) = w.json(args);
        if code != Some(4) || doc["clean"] != false || places(&doc) != [place] {
            wrong.push(format!(
                "{args:?} ends with {code:?}, clean {}, not judged {}",
                doc["clean"], doc["not_judged"]
            ));
        }
        if doc["diff"]["entries"][0]["base"]["state"] != "StaticCandidate" {
            wrong.push(format!("no finding stood there before: {}", doc["diff"]));
        }
    }
    let at = format!("The write at {place:?} {NO_CHECK}");
    for (args, wanted) in [
        (
            &[][..],
            format!("  ? 1 permission check {OLD}, {WORSE} {place:?}"),
        ),
        (
            &["why"],
            format!("\n? Permission check {OLD}, {WORSE} {place:?}\n"),
        ),
        (&["check"], format!("\n{at}\n")),
        (&["--agent"], agent_line(file)),
        (&["check", "--for-agent"], agent_line(file)),
    ] {
        let out = w.veryn(args);
        let text = String::from_utf8_lossy(&out.stdout);
        if out.status.code() != Some(4)
            || !text.contains(&wanted)
            || text.contains("No regression found")
            || text.contains("nothing to flag")
        {
            wrong.push(format!(
                "{args:?} ends with {:?}: {text}",
                out.status.code()
            ));
        }
    }
    wrong
}

/// The finding is still there, no file differs, and nothing is an open question.
fn unchanged(w: &Work, args: &[&str]) {
    let (code, doc) = w.json(&[args, &["--json"]].concat());
    assert_eq!((code, &doc["clean"]), (Some(0), &json!(true)), "{doc}");
    assert_eq!(
        doc["diff"]["entries"][0]["head"]["state"],
        "StaticCandidate"
    );
    assert!(doc.get("not_judged").is_none(), "{doc}");
}

#[test]
fn a_finding_that_loses_its_last_check_is_no_pass_in_any_form() {
    let w = old(|_| {});
    edit(&w, FILE, GUARD, "");
    let place = "src/workspace.ts:11:9";
    assert_eq!(silent_forms(&w, FILE, place), [""; 0]);
    let title = "veryn. 1 file changed since your last commit, no file found that depends on it";
    assert_eq!(
        text(&w, &[], 4),
        format!("{title}\n  ? 1 permission check {OLD}, {WORSE} {place:?} (veryn why)\n{MAP}")
    );
    let start = "Incomplete, not an error or a pass. Do not edit automatically. unknown=0 ambiguous=0 skipped=0. Rollout no endpoint change.";
    let agent = text(&w, &["--agent"], 4);
    assert!(
        agent.starts_with(&format!("{start}{}", agent_line(FILE))),
        "{agent}"
    );
    assert!(agent.len() <= 350 && agent.lines().count() == 1, "{agent}");
    assert_eq!(text(&w, &["check", "--for-agent"], 4), agent);
    assert!(text(&w, &["check"], 4).ends_with(&format!(
        "\nComparing against HEAD.\nIncomplete check. This is not an error or a pass.\nThe write at {place:?} {NO_CHECK}\nRollout no endpoint change. Previously unmatched links: 0.\n"
    )));
    let reason = "veryn notices a lost check only where it confirmed one before the change.";
    let why = text(&w, &["why"], 4);
    assert!(
        why.contains(&format!("{WORSE} {place:?}\n{reason}\n")),
        "{why}"
    );
    let map = fs::read_to_string(w.at(".git/veryn/map.html")).unwrap();
    for part in [
        "Check incomplete",
        &format!("1 permission check {OLD}, {WORSE}</strong> <code>{place}</code>"),
    ] {
        assert!(map.contains(part), "{part}");
    }
    assert!(!map.contains("No open points reported"));
    // The entry behind the place can be found in the comparison.
    let (_, doc) = w.json(&["--json"]);
    assert_eq!(doc["not_judged"][0]["id"], doc["diff"]["entries"][0]["id"]);
}

#[test]
fn an_explicit_base_the_index_and_a_branch_follow_the_same_rule() {
    let w = old(|_| {});
    w.leave_main();
    edit(&w, FILE, GUARD, "");
    for base in ["HEAD", "main"] {
        let agent = text(&w, &["check", base, "--for-agent"], 4);
        assert!(agent.contains(&agent_line(FILE)), "{base}: {agent}");
    }
    unchanged(&w, &["check", "--staged"]);
    w.git(&["add", FILE]);
    let staged = text(&w, &["check", "--staged", "--for-agent"], 4);
    assert!(staged.contains(&agent_line(FILE)), "{staged}");
    w.commit_index();
    assert_eq!(silent_forms(&w, FILE, "src/workspace.ts:11:9"), [""; 0]);
    assert!(text(&w, &[], 4).starts_with("veryn. 1 file changed on this branch,"));
}

/// Some of these changes are harmless, but nothing here can tell that.
#[test]
fn any_file_that_differs_leaves_an_old_finding_open() {
    type Change<'a> = (&'a str, &'a dyn Fn(&Work));
    let middleware = |check: &str| {
        format!(
            "import {{ requireWorkspaceAdmin }} from \"./auth\";\n\nexport async function middleware(request) {{\n{check}}}\n"
        )
    };
    let guarded = middleware("  await requireWorkspaceAdmin(request.user, request.ws);\n");
    let changes: [Change<'_>; 11] = [
        ("the check in src/middleware.ts is gone", &|w| {
            w.write("src/middleware.ts", middleware(""));
        }),
        ("src/middleware.ts is gone", &|w| {
            fs::remove_file(w.at("src/middleware.ts")).unwrap();
        }),
        ("a route no longer asks for an admin", &|w| {
            edit(w, "src/routes.ts", "admin: true", "admin: false");
        }),
        ("a route loses its guard", &|w| {
            edit(w, "src/routes.ts", "[requireWorkspaceAdmin]", "[]");
        }),
        ("a comment in a file that nothing imports", &|w| {
            edit(w, "src/keep.ts", "= 1;\n", "= 1;\n// a note\n");
        }),
        ("only the mode of a file", &|w| {
            let mode = fs::Permissions::from_mode(0o755);
            fs::set_permissions(w.at("src/keep.ts"), mode).unwrap();
        }),
        ("a new file", &|w| {
            w.write("src/new.ts", "export const n = 1;\n")
        }),
        ("an empty new file", &|w| w.write("src/new.ts", "")),
        ("a document", &|w| w.write("README.md", "# more\n")),
        ("a file that is skipped", &|w| {
            w.write("logo.png", b"\x89PNG\0\0")
        }),
        ("a commit of a branch", &|w| {
            w.leave_main();
            w.write("src/keep.ts", "export const keep = 2;\n");
            w.commit(&["src/keep.ts"]);
        }),
    ];
    let mut wrong = Vec::new();
    for (name, change) in changes {
        let w = old(|w| {
            w.write("src/middleware.ts", &guarded);
            w.write("src/routes.ts", "import { requireWorkspaceAdmin } from \"./auth\";\nimport { updateWorkspace } from \"./workspace\";\nexport const routes = [\n  { path: \"/a\", handler: updateWorkspace, admin: true },\n  { path: \"/b\", handler: updateWorkspace, before: [requireWorkspaceAdmin] },\n];\n");
            w.write("src/keep.ts", "export const keep = 1;\n");
            w.write("README.md", "# demo\n");
            if name == "a file that is skipped" {
                w.write("logo.png", b"\x89PNG\0");
            }
        });
        change(&w);
        // Anything else that is incomplete would end with 4 too and hide a missing rule.
        let (_, doc) = w.json(&["--json"]);
        assert_ne!(
            super::complete(&doc),
            matches!(name, "a document" | "a file that is skipped"),
            "{name}: {doc}"
        );
        let forms = silent_forms(&w, FILE, PLACE);
        wrong.extend(forms.iter().map(|form| format!("{name}: {form}")));
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

#[test]
fn without_a_difference_the_old_finding_is_no_question() {
    let w = old(|_| {});
    unchanged(&w, &["check", "HEAD"]);
    w.leave_main();
    for text in ["export const n = 1;\n", "export const n = 2;\n"] {
        w.write("src/keep.ts", text);
        w.commit(&["src/keep.ts"]);
    }
    fs::remove_file(w.at("src/keep.ts")).unwrap();
    w.git(&["rm", "--quiet", "--cached", "src/keep.ts"]);
    w.commit_index();
    // Three commits that cancel each other out.
    for args in [&[][..], &["check"], &["check", "main"]] {
        unchanged(&w, args);
    }
    for args in [&["--agent"][..], &["check", "--for-agent"]] {
        assert_eq!(text(&w, args, 0), "");
    }
    let receipt = text(&w, &[], 0);
    assert!(
        receipt.contains(&format!(
            "\n  ! 1 permission check {OLD} {PLACE:?} (veryn why)\n"
        )),
        "{receipt}"
    );
    for args in [&[][..], &["why"], &["check"]] {
        assert!(!text(&w, args, 0).contains("cannot say if"), "{args:?}");
    }
    let map = fs::read_to_string(w.at(".git/veryn/map.html")).unwrap();
    assert!(map.contains(OLD) && !map.contains("cannot say if"));
}

/// The write uses a row from a declared loader, and only that loader checks it. Files so many
/// imports away are not on the map.
#[test]
fn a_check_that_is_lost_four_imports_away_reaches_the_write() {
    let rows = |check: &str| {
        format!(
            "import {{ requireWorkspaceAdmin }} from \"./auth\";\nimport {{ loadWorkspace }} from \"./db\";\n\nexport async function loadOwned(user, id) {{\n  const ws = await loadWorkspace(id);\n{check}  return ws;\n}}\n"
        )
    };
    let loader = || {
        old(|w| {
            w.write(FILE, "import { loadOwned } from \"./b1\";\nimport { saveWorkspace } from \"./db\";\n\nexport async function updateWorkspace(user, wsId) {\n  const ws = await loadOwned(user, wsId);\n  await saveWorkspace(ws, {});\n}\n");
            for (file, next) in [("b1", "b2"), ("b2", "b3"), ("b3", "rows")] {
                let text = format!("export {{ loadOwned }} from \"./{next}\";\n");
                w.write(&format!("src/{file}.ts"), text);
            }
            w.write("src/rows.ts", rows(GUARD));
            w.write("src/plain.ts", rows(""));
            let policy = fs::read_to_string(w.at("policy.toml")).unwrap();
            w.write("policy.toml", policy + "\n[[loader]]\ncallee = { import = \"./b1\", name = \"loadOwned\" }\nreturns_row = { table = \"workspaces\", key_arg = 1 }\n");
        })
    };
    let w = loader();
    edit(&w, "src/rows.ts", GUARD, "");
    assert_eq!(silent_forms(&w, FILE, "src/workspace.ts:6:9"), [""; 0]);
    let (_, doc) = w.json(&["--json"]);
    let nodes = doc["graph"]["nodes"].as_array().unwrap();
    assert!(!nodes.is_empty() && nodes.iter().all(|node| node["path"] != FILE));
    // A file between leads to another loader, which has no check.
    let w = loader();
    edit(&w, "src/b3.ts", "./rows", "./plain");
    assert_eq!(silent_forms(&w, FILE, "src/workspace.ts:6:9"), [""; 0]);
}

/// A second function with a write of its own in src/other.ts.
fn two(w: &Work, name: &str) {
    w.fixture(name, FILE);
    let other = fs::read_to_string(w.at(FILE)).unwrap();
    w.write(
        "src/other.ts",
        other.replace("updateWorkspace", "updateOther"),
    );
    w.fixture("label_exit_twin", FILE);
    let policy = fs::read_to_string(w.at("policy.toml")).unwrap();
    let entry = "\n[[entrypoint]]\nmatch = { file = \"src/other.ts\", export = \"updateOther\" }\nprincipal = \"param:0\"\n";
    w.write("policy.toml", policy + entry);
}

#[test]
fn a_new_loss_beside_an_old_finding_shows_both() {
    let w = old(|w| two(w, "label_exit"));
    // One of the two checks goes, so the other write is confirmed no longer.
    let checked = "      await requireWorkspaceAdmin(user, ws);\n      break";
    edit(&w, "src/other.ts", checked, "      break");
    let (code, doc) = w.json(&["--json"]);
    assert_eq!(code, Some(3), "{doc}");
    assert_eq!(places(&doc), [PLACE]);
    let lost = "lost \"src/other.ts:12:9\" Restore the permission check before the write.";
    let agent = text(&w, &["--agent"], 3);
    assert!(
        agent.contains(&format!("{lost}{}", agent_line(FILE))),
        "{agent}"
    );
    let full = text(&w, &["check"], 3);
    assert!(
        full.contains(&format!("{lost}\nThe write at {PLACE:?} {NO_CHECK}\n")),
        "{full}"
    );
    let receipt = text(&w, &[], 3);
    for part in [
        "\n  ! 1 needs a look \"src/other.ts:12:9\"".into(),
        format!("\n  ? 1 permission check {OLD}, {WORSE} {PLACE:?}"),
    ] {
        assert!(receipt.contains(&part), "{part}: {receipt}");
    }
    let why = text(&w, &["why"], 3);
    assert!(why.contains(&format!("\n? Permission check {OLD}, {WORSE} {PLACE:?}\n")));
    let map = fs::read_to_string(w.at(".git/veryn/map.html")).unwrap();
    assert!(map.contains(WORSE) && !map.contains("No open points reported"));
}

#[test]
fn several_old_findings_are_counted_and_the_first_one_is_named() {
    let w = old(|w| two(w, "label_exit_twin"));
    w.write("src/keep.ts", "export const keep = 1;\n");
    let (code, doc) = w.json(&["--json"]);
    assert_eq!(code, Some(4), "{doc}");
    let all = places(&doc);
    let first = all[0];
    let file = first.strip_suffix(":12:9").unwrap();
    let mut sorted = all.clone();
    sorted.sort_unstable();
    assert_eq!(sorted, ["src/other.ts:12:9", PLACE]);
    let agent = text(&w, &["--agent"], 4);
    assert!(
        agent.contains(&format!(" 2 writes, the first in {file:?}, {NO_CHECK}")),
        "{agent}"
    );
    let full = text(&w, &["check"], 4);
    assert!(
        full.contains(&format!("\n2 writes, the first at {first:?}, {NO_CHECK}\n")),
        "{full}"
    );
    let receipt = text(&w, &[], 4);
    let question = format!("  ? 2 permission checks {OLD}, {WORSE} {first:?} (veryn why)\n");
    assert!(receipt.contains(&question), "{receipt}");
    let map = fs::read_to_string(w.at(".git/veryn/map.html")).unwrap();
    assert!(map.contains(&format!("{WORSE}</strong> <code>{first}</code>")));
    let why = text(&w, &["why"], 4);
    for place in all {
        let line = format!("\n? Permission check {OLD}, {WORSE} {place:?}\n");
        assert!(why.contains(&line), "{why}");
    }
}

#[test]
fn a_finding_that_the_change_repairs_is_clean() {
    let w = old(|_| {});
    w.fixture("label_exit", FILE);
    let (code, doc) = w.json(&["--json"]);
    assert_eq!(code, Some(0), "{doc}");
    assert_eq!(doc["diff"]["entries"][0]["class"], "gained");
    assert!(doc.get("not_judged").is_none() && text(&w, &["--agent"], 0).is_empty());
}

/// The hook shows a notice again if its text changes.
#[test]
fn agents_read_the_same_text_while_the_write_moves_in_its_file() {
    let w = old(|_| {});
    let before = fs::read_to_string(w.at(FILE)).unwrap();
    let mut seen = Vec::new();
    for lines in ["// one\n", "// one\n// two\n"] {
        w.write(FILE, format!("{lines}{before}"));
        let short = text(&w, &["--agent"], 4);
        assert_eq!(text(&w, &["check", "--for-agent"], 4), short);
        assert!(short.contains(&agent_line(FILE)), "{short}");
        let (_, doc) = w.json(&["--json"]);
        seen.push((short, places(&doc)[0].to_owned()));
    }
    assert_eq!(seen[0].0, seen[1].0);
    assert_eq!(
        [&*seen[0].1, &*seen[1].1],
        ["src/workspace.ts:13:9", "src/workspace.ts:14:9"]
    );
}

#[test]
fn unusual_file_names_are_named_in_full() {
    for name in [
        "src/my workspace.ts",
        "src/wörk.ts",
        "src/quote\"d.ts",
        "src/it's (1).ts",
        "src/a:5:9.ts",
    ] {
        let w = old(|w| {
            fs::rename(w.at(FILE), w.at(name)).unwrap();
            let policy = fs::read_to_string(w.at("policy.toml")).unwrap();
            let quoted = name.replace('"', "\\\"");
            w.write("policy.toml", policy.replace(FILE, &quoted));
        });
        edit(&w, name, GUARD, "");
        let forms = silent_forms(&w, name, &format!("{name}:11:9"));
        assert_eq!(forms, [""; 0], "{name}");
    }
}

#[test]
fn other_languages_name_the_write_too() {
    let script = (
        "import { admin } from \"authlib\";\nimport { publish } from \"dblib\";\nexport function run(u, r, flag) {\n",
        "  if (flag) admin(u, r);\n",
        "  publish(r);\n}\n",
    );
    let python = (
        "from authlib import admin\nfrom dblib import publish\ndef run(u, r, flag):\n",
        "    if flag:\n        admin(u, r)\n",
        "    publish(r)\n",
    );
    for (ext, lang, (open, check, end)) in [
        ("tsx", "tsx", script),
        ("js", "javascript", script),
        ("py", "python", python),
    ] {
        let file = format!("src/a.{ext}");
        // The write has an entry here only if the policy names each callee in both forms.
        let both = |module: &str, name: &str| {
            [
                format!("{{ import = \"{module}\", name = \"{name}\" }}"),
                format!("{{ lang = \"{lang}\", module = \"{module}\", name = \"{name}\" }}"),
            ]
        };
        let guards = both("authlib", "admin").map(|callee| format!("[[guard]]\ncallee = {callee}\nkind = \"throws\"\nestablishes = {{ pred = \"Admin\", args = [\"arg:0\", \"arg:1\"] }}\n")).concat();
        let sinks = both("dblib", "publish")
            .map(|callee| {
                format!("[[sink]]\ncallee = {callee}\naction = \"update\"\nresource = \"arg:0\"\n")
            })
            .concat();
        let w = Work::new(|w| {
            for name in ["src/auth.ts", "src/db.ts", FILE] {
                fs::remove_file(w.at(name)).unwrap();
            }
            w.write(
                "package.json",
                "{\"dependencies\": {\"authlib\": \"1.0.0\", \"dblib\": \"1.0.0\"}}\n",
            );
            w.write("policy.toml", format!("schema_version = 0\n[[entrypoint]]\nmatch = {{ file = \"{file}\", export = \"run\" }}\nprincipal = \"param:0\"\n{guards}[[implies]]\nfrom = \"Admin(p,r)\"\nto = \"Allowed(p,'update',r)\"\n{sinks}"));
            w.write(&file, format!("{open}{check}{end}"));
        });
        edit(&w, &file, check, "");
        let (_, doc) = w.json(&["--json"]);
        let place = doc["diff"]["entries"][0]["head"]["at"].as_str().unwrap();
        assert_eq!(silent_forms(&w, &file, place), [""; 0], "{ext}");
    }
}

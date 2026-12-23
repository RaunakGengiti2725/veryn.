//! Which commit does a short command compare with? In every repository here a commit of the
//! branch removes a permission check, so a comparison with HEAD cannot see the loss: it ends
//! with 4, because the finding stands in HEAD already. A file that only a checkout changed
//! must not cause that comparison, and a real edit must stay one.
//!
//! A file that only looks changed is a `.ts` file: an image or a document would make the run
//! incomplete and hide a silent exit 0. `git status` never runs before veryn, because it
//! renews the time stamps in the index.
use super::Repo;
use serde_json::Value;
use std::{
    collections::BTreeSet,
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    thread,
    time::{Duration, SystemTime},
};

const FIRST: &str = "export const first = 1;\nexport const second = 2;\n";
const OTHER: &str = "export const third = 3;\n";

fn crlf(text: &str) -> String {
    text.replace('\n', "\r\n")
}

fn large() -> String {
    let rows = (0..45_000).map(|n| format!("  \"package-{n}\": \"1.0.{n}\",\n"));
    let text = format!("{{\n{}  \"end\": \"1\"\n}}\n", rows.collect::<String>());
    assert!(text.len() > 1_100_000);
    text
}

/// A repository with its own home folder, so that no setting of this machine counts.
struct Work {
    repo: Repo,
    env: Vec<(&'static str, String)>,
}

impl Drop for Work {
    fn drop(&mut self) {
        // One row locks this folder, and then nobody could remove it.
        let _ = fs::set_permissions(self.at("docs"), fs::Permissions::from_mode(0o755));
    }
}

impl Work {
    /// `main` holds the check. `extra` adds what the row is about.
    fn new(extra: impl FnOnce(&Work)) -> Self {
        let work = Self {
            repo: Repo::new(),
            env: vec![],
        };
        fs::create_dir(work.at(".git/home")).unwrap();
        for file in ["policy.toml", "src/auth.ts", "src/db.ts"] {
            work.fixture("label_exit", file);
        }
        work.fixture("label_exit", "src/workspace.ts");
        extra(&work);
        work.commit(&["."]);
        work
    }

    /// The same, and a commit of the branch removes the check.
    fn branch(extra: impl FnOnce(&Work)) -> Self {
        let work = Self::new(extra);
        work.leave_main();
        work.fixture("label_exit_twin", "src/workspace.ts");
        work.commit(&["src/workspace.ts"]);
        work
    }

    fn leave_main(&self) {
        self.git(&["symbolic-ref", "HEAD", "refs/heads/feature"]);
        self.git(&["update-ref", "HEAD", "refs/heads/main"]);
    }

    fn at(&self, file: &str) -> PathBuf {
        self.repo.0.join(file)
    }

    fn fixture(&self, name: &str, file: &str) {
        let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/ts");
        self.write(file, fs::read(from.join(name).join(file)).unwrap());
    }

    fn write(&self, file: &str, text: impl AsRef<[u8]>) {
        let path = self.at(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn command(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        command
            .current_dir(&self.repo.0)
            .env("HOME", self.at(".git/home"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env_remove("XDG_CONFIG_HOME");
        for who in ["AUTHOR", "COMMITTER"] {
            command
                .env(format!("GIT_{who}_NAME"), "Example")
                .env(format!("GIT_{who}_EMAIL"), "example@example.invalid");
        }
        command
    }

    fn git(&self, args: &[&str]) -> String {
        self.git_in(".", args)
    }

    fn git_in(&self, folder: &str, args: &[&str]) -> String {
        let out = self
            .command("git")
            .current_dir(self.at(folder))
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?} {out:?}");
        String::from_utf8(out.stdout).unwrap().trim_end().into()
    }

    fn commit(&self, paths: &[&str]) {
        self.git(&[&["add", "--"], paths].concat());
        self.commit_index();
    }

    fn commit_index(&self) {
        let tree = self.git(&["write-tree"]);
        let mut args = vec!["commit-tree", &tree, "-m", "fixture"];
        let head = self
            .command("git")
            .args(["rev-parse", "--verify", "--quiet", "HEAD"])
            .output()
            .unwrap();
        let head = String::from_utf8(head.stdout).unwrap();
        if !head.is_empty() {
            args.extend(["-p", head.trim_end()]);
        }
        let id = self.git(&args);
        self.git(&["update-ref", "HEAD", &id]);
    }

    /// Stores exactly these bytes, whatever the attributes say.
    fn raw(&self, file: &str, bytes: &[u8]) {
        self.write(".git/raw", bytes);
        let id = self.git(&["hash-object", "-w", "--no-filters", ".git/raw"]);
        self.git(&["update-index", "--add", "--cacheinfo", "100644", &id, file]);
        self.commit_index();
    }

    /// Writes every tracked file again, as a new clone would.
    fn checkout(&self) {
        for file in self.git(&["ls-files", "-z"]).split_terminator('\0') {
            if self.at(file).symlink_metadata().is_ok_and(|m| m.is_file()) {
                fs::remove_file(self.at(file)).unwrap();
            }
        }
        self.git(&["checkout-index", "--all", "--force", "--index"]);
    }

    fn age(&self, file: &str, days: u64) {
        let time = SystemTime::now() - Duration::from_secs(days * 86_400);
        let file = fs::File::options().write(true).open(self.at(file)).unwrap();
        file.set_modified(time).unwrap();
    }

    /// The index is now clearly younger than these files, and Git trusts it.
    fn trust(&self, files: &[&str]) {
        for file in files {
            self.age(file, 9);
        }
        self.git(&["update-index", "-q", "--refresh"]);
    }

    fn filter(&self, name: &str) {
        self.git(&[
            "config",
            &format!("filter.{name}.clean"),
            "sed s/REAL/pointer/",
        ]);
        self.git(&[
            "config",
            &format!("filter.{name}.smudge"),
            "sed s/pointer/REAL/",
        ]);
        self.git(&["config", &format!("filter.{name}.required"), "true"]);
    }

    fn veryn(&self, args: &[&str]) -> Output {
        let mut command = self.command(env!("CARGO_BIN_EXE_veryn"));
        command.envs(self.env.iter().map(|(key, value)| (key, value)));
        command.args(args).output().unwrap()
    }

    fn json(&self, args: &[&str]) -> (Option<i32>, Value) {
        let out = self.veryn(args);
        let doc = serde_json::from_slice(&out.stdout);
        (out.status.code(), doc.unwrap_or_else(|_| panic!("{out:?}")))
    }
}

/// Exit code, base label, changed files and open files of a run.
#[derive(Debug, PartialEq, Clone, Copy)]
struct Seen<'a>(i32, &'a str, u64, usize);

/// Stands for exit code 4 if nothing is open but a finding that the base has too. A row that
/// wants a plain 4 needs another reason, or it would pass beside such a finding in any case.
const KEPT: i32 = 104;

/// Whether everything was read and compared, so that only an old finding can be open.
/// `not_needed` also says that every sender and receiver is certain.
fn complete(doc: &Value) -> bool {
    let diff = &doc["diff"];
    ["skipped", "unknown", "ambiguous"]
        .iter()
        .all(|key| doc[*key] == 0)
        && doc["importers_incomplete"] == false
        && doc["rollout_status"] == "not_needed"
        && diff["comparable"] == true
        && diff["policy_changed"] == false
        && diff["attention"] == 0
        && [diff, &diff["base"], &diff["head"]]
            .iter()
            .all(|side| side["complete"] == true)
}

fn open(doc: &Value) -> Vec<&str> {
    let rows = doc["guard"].as_array().unwrap().iter();
    rows.filter(|row| row["reason"] == "not_compared" && row["side"] == "head")
        .map(|row| row["path"].as_str().unwrap())
        .collect()
}

/// Path and status of every row that Git reports.
fn listed(doc: &Value) -> Vec<(&str, &str)> {
    let rows = doc["git_changes"].as_array().unwrap().iter();
    rows.map(|row| {
        (
            row["path"].as_str().unwrap(),
            row["status"].as_str().unwrap(),
        )
    })
    .collect()
}

type Row<'a> = (&'a str, &'a (dyn Fn() -> Work + Sync), Seen<'a>);

/// Runs all rows and names every wrong one, not only the first.
fn check(rows: &[Row<'_>]) {
    let failures: Vec<_> = thread::scope(|scope| {
        let runs: Vec<_> = rows
            .iter()
            .map(|(name, make, want)| scope.spawn(move || look(name, &make(), *want)))
            .collect();
        runs.into_iter()
            .filter_map(|run| run.join().expect("a row stopped"))
            .collect()
    });
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

fn look(name: &str, work: &Work, want: Seen<'_>) -> Option<String> {
    let (code, doc) = work.json(&["--json"]);
    let open = open(&doc);
    let kept = code == Some(4) && doc["not_judged"].is_array() && complete(&doc);
    let seen = Seen(
        if kept { KEPT } else { code.unwrap_or(-1) },
        doc["base"]["label"].as_str().unwrap_or("no base"),
        doc["graph"]["counts"]["files_changed"]
            .as_u64()
            .unwrap_or(9_999),
        open.len(),
    );
    let agent = work.veryn(&["--agent"]);
    let mut wrong = Vec::new();
    if seen != want {
        wrong.push(format!("wanted {want:?}, got {seen:?}"));
    }
    if agent.status.code() != code || agent.stdout.is_empty() != (code == Some(0)) {
        wrong.push(format!("the agent form says {agent:?}"));
    }
    if !open.is_empty() && (doc["clean"] != false || !doc["head"]["commit"].is_null()) {
        wrong.push("an open file passes as clean or as the commit".into());
    }
    if want.1 == "main" && want.3 == 0 && doc["head"]["commit"].is_null() {
        wrong.push("the commit of the branch is not named".into());
    }
    let nodes = doc["graph"]["nodes"].as_array().unwrap();
    let names: Vec<_> = nodes
        .iter()
        .filter(|node| node["change"] != "none")
        .map(|node| node["path"].to_string())
        .collect();
    (!wrong.is_empty()).then(|| {
        let changes = &doc["git_changes"];
        format!(
            "{name}: {} [changed {names:?}, open {open:?}, git {changes}]",
            wrong.join("; ")
        )
    })
}

const LOST: Seen<'static> = Seen(3, "main", 1, 0);

#[test]
fn a_checkout_that_only_converts_files_is_compared_with_main() {
    let ends = |rule: &'static str| {
        Work::branch(|w| {
            w.write(".gitattributes", rule);
            w.write("docs/a.ts", FIRST);
        })
    };
    check(&[
        ("nothing converted", &|| Work::branch(|_| {}), LOST),
        (
            "text eol=crlf",
            &|| {
                let w = ends("*.ts text eol=crlf\n");
                w.checkout();
                w
            },
            LOST,
        ),
        (
            "text eol=crlf, an executable file",
            &|| {
                let w = Work::branch(|w| {
                    w.write(".gitattributes", "docs/*.ts text eol=crlf\n");
                    w.write("docs/a.ts", FIRST);
                    let mode = fs::Permissions::from_mode(0o755);
                    fs::set_permissions(w.at("docs/a.ts"), mode).unwrap();
                });
                w.checkout();
                let entry = w.git(&["ls-files", "--stage", "docs/a.ts"]);
                assert!(entry.starts_with("100755"), "{entry}");
                assert!(fs::read(w.at("docs/a.ts")).unwrap().contains(&b'\r'));
                w
            },
            LOST,
        ),
        (
            "core.autocrlf=true, also for the policy",
            &|| {
                let w = Work::branch(|w| w.write("docs/a.ts", FIRST));
                w.git(&["config", "core.autocrlf", "true"]);
                w.checkout();
                assert!(fs::read(w.at("policy.toml")).unwrap().contains(&b'\r'));
                let (_, doc) = w.json(&["--json"]);
                assert_eq!(doc["diff"]["policy_changed"], false);
                w
            },
            LOST,
        ),
        (
            "CRLF on disk with core.autocrlf=input",
            &|| {
                let w = ends("");
                w.git(&["config", "core.autocrlf", "input"]);
                w.write("docs/a.ts", crlf(FIRST));
                w
            },
            LOST,
        ),
        (
            "ident after a checkout",
            &|| {
                let w = Work::branch(|w| {
                    w.write(".gitattributes", "docs/*.ts ident\n");
                    w.write("docs/a.ts", format!("// $Id$\n{FIRST}"));
                });
                w.checkout();
                w
            },
            LOST,
        ),
        (
            // Git does not write the file again, so it still holds the old id.
            "ident after a commit in place",
            &|| {
                let w = Work::branch(|w| {
                    w.write(".gitattributes", "docs/*.ts ident\n");
                    w.write("docs/a.ts", format!("// $Id$\n{FIRST}"));
                });
                w.checkout();
                let text = fs::read_to_string(w.at("docs/a.ts")).unwrap();
                w.write("docs/a.ts", text.replace("second", "renamed"));
                w.commit(&["docs/a.ts"]);
                w
            },
            Seen(3, "main", 2, 0),
        ),
        (
            "working-tree-encoding",
            &|| {
                let w = Work::branch(|w| {
                    w.write(
                        ".gitattributes",
                        "docs/*.ts text working-tree-encoding=UTF-16LE\n",
                    );
                    let wide = FIRST.encode_utf16().flat_map(u16::to_le_bytes);
                    w.write("docs/a.ts", wide.collect::<Vec<_>>());
                });
                assert_eq!(w.git(&["show", "HEAD:docs/a.ts"]), FIRST.trim_end());
                w
            },
            LOST,
        ),
        (
            "a filter without a program",
            &|| {
                let w = ends("docs/*.ts text eol=crlf filter=demo\n");
                w.git(&["config", "filter.demo.clean", ""]);
                w.git(&["config", "filter.demo.required", "false"]);
                w.checkout();
                w
            },
            LOST,
        ),
        (
            // The index is of no help after that, but the hash of the file is.
            "a filter without a program, touched later",
            &|| {
                let w = ends("docs/*.ts text eol=crlf filter=demo\n");
                w.git(&["config", "filter.demo.clean", ""]);
                w.checkout();
                w.age("docs/a.ts", 5);
                w
            },
            LOST,
        ),
        (
            // The disk still has the bytes of HEAD, whatever is staged.
            "stored with CRLF, and staged without",
            &|| {
                let w = Work::new(|_| {});
                w.raw("docs/a.ts", crlf(FIRST).as_bytes());
                w.leave_main();
                w.fixture("label_exit_twin", "src/workspace.ts");
                w.commit(&["src/workspace.ts"]);
                w.write("docs/a.ts", crlf(FIRST));
                w.write(".git/info/attributes", "docs/*.ts text\n");
                w.git(&["add", "docs/a.ts"]);
                assert_eq!(w.git(&["diff", "--cached", "--name-only"]), "docs/a.ts");
                let (_, doc) = w.json(&["--json"]);
                assert_eq!(listed(&doc), [("src/workspace.ts", "M")]);
                w
            },
            LOST,
        ),
        (
            "staged, then taken back on disk",
            &|| {
                let w = ends("docs/*.ts text eol=crlf\n");
                w.checkout();
                let text = fs::read(w.at("docs/a.ts")).unwrap();
                w.write("docs/a.ts", crlf(OTHER));
                w.git(&["add", "docs/a.ts"]);
                w.write("docs/a.ts", text);
                w
            },
            LOST,
        ),
    ]);
}

/// `docs/a.ts` holds exactly these bytes in every commit, whatever the attributes say.
fn stored(rule: &str, bytes: &[u8]) -> Work {
    let w = Work::new(|w| w.write(".gitattributes", rule));
    w.raw("docs/a.ts", bytes);
    w.leave_main();
    w.fixture("label_exit_twin", "src/workspace.ts");
    w.commit(&["src/workspace.ts"]);
    w.checkout();
    w
}

/// The index is much younger than every file, so Git trusts what it recorded there.
fn later(w: &Work) {
    let index = fs::File::options()
        .write(true)
        .open(w.at(".git/index"))
        .unwrap();
    index
        .set_modified(SystemTime::now() + Duration::from_secs(3_600))
        .unwrap();
}

/// The index is as young as the file, as right after a checkout.
fn young(w: &Work, file: &str) {
    let time = w.at(".git/index").metadata().unwrap().modified().unwrap();
    let file = fs::File::options().write(true).open(w.at(file)).unwrap();
    file.set_modified(time).unwrap();
}

#[test]
fn an_object_that_git_would_store_in_another_way_is_no_edit() {
    let mixed: &[u8] = b"export const a = 1;\r\nexport const b = 2;\n";
    let ends = "docs/*.ts text eol=crlf\n";
    let wanted = |w: &Work, named: bool| {
        // The control: the hash differs, so only the bytes of a checkout can prove it.
        let hash = w.git(&["hash-object", "docs/a.ts"]);
        assert_ne!(hash, w.git(&["rev-parse", "HEAD:docs/a.ts"]));
        let listed = w.git(&["--no-optional-locks", "diff-files", "--name-only"]);
        assert_eq!(listed.contains("docs/a.ts"), named, "{listed:?}");
    };
    check(&[
        (
            "mixed line ends right after a checkout",
            &|| {
                let w = stored(ends, mixed);
                young(&w, "docs/a.ts");
                wanted(&w, true);
                w
            },
            LOST,
        ),
        (
            "mixed line ends, the index is younger",
            &|| {
                let w = stored(ends, mixed);
                later(&w);
                wanted(&w, false);
                w
            },
            LOST,
        ),
        (
            "mixed line ends in another encoding",
            &|| {
                let rule = "docs/*.ts text eol=crlf working-tree-encoding=UTF-16LE\n";
                let w = stored(rule, mixed);
                young(&w, "docs/a.ts");
                wanted(&w, true);
                w
            },
            LOST,
        ),
        (
            "mixed line ends, saved with other line ends",
            &|| {
                let w = stored(ends, mixed);
                w.write("docs/a.ts", "export const a = 1;\nexport const b = 2;\n");
                w
            },
            Seen(3, "main", 2, 1),
        ),
        (
            "mixed line ends, edited",
            &|| {
                let w = stored(ends, mixed);
                w.write(
                    "docs/a.ts",
                    "export const a = 1;\r\nexport const b = 3;\r\n",
                );
                w
            },
            Seen(KEPT, "HEAD", 1, 0),
        ),
        (
            "an old id in the object",
            &|| {
                let w = stored(
                    "docs/*.ts ident\n",
                    b"// $Id: 123abc $\nexport const a = 1;\n",
                );
                young(&w, "docs/a.ts");
                wanted(&w, true);
                w
            },
            LOST,
        ),
        (
            "a keyword without an id in the object",
            &|| stored("docs/*.ts ident\n", b"// $Id:$\nexport const a = 1;\n"),
            LOST,
        ),
        (
            // A checkout drops this call, so the object must not speak for the disk.
            "code in the keyword of the object",
            &|| {
                let w = stored("docs/*.ts ident\n", b"/* $Id:*/first();/*$ */\n");
                assert!(
                    !fs::read_to_string(w.at("docs/a.ts"))
                        .unwrap()
                        .contains("first")
                );
                w
            },
            Seen(3, "main", 2, 1),
        ),
        (
            // Git takes away one CR of two, and `git status` is clean.
            "two CR before a line end",
            &|| {
                let w = Work::branch(|w| {
                    w.write(".gitattributes", "docs/*.ts text\n");
                    w.write(
                        "docs/a.ts",
                        "export const a = 1;\r\r\nexport const b = 2;\r\r\n",
                    );
                });
                let hash = w.git(&["hash-object", "docs/a.ts"]);
                assert_eq!(hash, w.git(&["rev-parse", "HEAD:docs/a.ts"]));
                w
            },
            LOST,
        ),
    ]);
}

/// Writes `text` with the size and the time of the old content, as some tools do.
fn write_unseen(w: &Work, file: &str, text: &str) {
    let old = w.at(file).metadata().unwrap();
    assert_eq!(old.len(), text.len() as u64);
    // Git compares whole seconds.
    thread::sleep(Duration::from_millis(1_100));
    w.write(file, text);
    let file = fs::File::options().write(true).open(w.at(file)).unwrap();
    file.set_modified(old.modified().unwrap()).unwrap();
}

#[test]
fn an_edit_that_keeps_size_and_time_is_seen_with_every_configuration() {
    // The settings make Git itself blind, so `git status` is clean in all these repositories.
    for (key, value) in [("core.trustctime", "false"), ("core.checkStat", "minimal")] {
        let blind = |w: &Work| {
            w.git(&["config", key, value]);
            w.git(&["update-index", "-q", "--refresh"]);
        };
        let unseen = |w: &Work| assert_eq!(w.git(&["diff-files", "--name-only"]), "", "{key}");
        thread::scope(|scope| {
            scope.spawn(|| {
                // The edit on disk removes the check, and only a filter touches the file.
                let w = Work::new(|w| {
                    w.write(".gitattributes", "src/*.ts filter=demo\n");
                    let bad = Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("../../fixtures/ts/label_exit_twin/src/workspace.ts");
                    let good = fs::read_to_string(w.at("src/workspace.ts")).unwrap();
                    let bad = fs::read_to_string(bad).unwrap();
                    let size = good.len().max(bad.len());
                    w.write("src/workspace.ts", format!("{good:size$}"));
                    w.write(".git/bad", format!("{bad:size$}"));
                });
                for file in ["src/auth.ts", "src/db.ts", "src/workspace.ts"] {
                    w.age(file, 9);
                }
                w.git(&["config", "filter.demo.clean", "cat"]);
                blind(&w);
                w.leave_main();
                let bad = fs::read_to_string(w.at(".git/bad")).unwrap();
                write_unseen(&w, "src/workspace.ts", &bad);
                unseen(&w);
                let (code, doc) = w.json(&["--json"]);
                assert_eq!(code, Some(3), "{key}: {doc}");
                assert_eq!(open(&doc), ["src/workspace.ts"], "{key}");
                assert_eq!(listed(&doc), [("src/workspace.ts", "M")], "{key}");
            });
            scope.spawn(|| {
                let w = Work::branch(|w| w.write("data/rows.json", large()));
                w.age("data/rows.json", 9);
                blind(&w);
                write_unseen(
                    &w,
                    "data/rows.json",
                    &large().replace("\"1.0.7\"", "\"1.0.8\""),
                );
                unseen(&w);
                let wrong = look("a large file", &w, Seen(4, "HEAD", 1, 0));
                assert_eq!(wrong, None, "{key}");
                let (_, doc) = w.json(&["--json"]);
                assert_eq!(listed(&doc), [("data/rows.json", "M")], "{key}");
            });
        });
    }
}

#[test]
fn git_changes_names_what_differs_and_nothing_that_was_only_touched() {
    let make = |change: &dyn Fn(&Work)| {
        let w = Work::branch(|w| {
            w.write("docs/a.ts", FIRST);
            w.write("docs/b.ts", OTHER);
            w.write("run.sh", "echo 1\n");
        });
        w.trust(&["docs/a.ts", "docs/b.ts", "run.sh"]);
        change(&w);
        w.json(&["--json"]).1
    };
    let lost = ("src/workspace.ts", "M");
    let executable = |w: &Work| {
        fs::set_permissions(w.at("run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
    };
    let doc = make(&|w| w.age("docs/a.ts", 5));
    assert_eq!(
        (listed(&doc), &doc["base"]["label"]),
        (vec![lost], &Value::from("main"))
    );
    let doc = make(&|w| {
        w.age("docs/a.ts", 5);
        w.write("docs/b.ts", FIRST);
    });
    assert_eq!(
        (listed(&doc), &doc["base"]["label"]),
        (vec![("docs/b.ts", "M")], &Value::from("HEAD"))
    );
    // Staged with other content, but the disk holds the bytes of the commit.
    let doc = make(&|w| {
        w.write("docs/a.ts", OTHER);
        w.git(&["add", "docs/a.ts"]);
        w.write("docs/a.ts", FIRST);
    });
    assert_eq!(listed(&doc), [lost]);
    // The content is the same, but the mode is not.
    let doc = make(&executable);
    assert_eq!(listed(&doc), [("run.sh", "M"), lost]);
    assert_eq!(doc["base"]["label"], "main");
    // Nobody knows whether this file is still the one of the branch. That its bytes
    // are those of main is no reason to leave out what Git names.
    let doc = make(&|w| {
        w.write("docs/a.ts", OTHER);
        w.commit(&["docs/a.ts"]);
        w.git(&["config", "filter.demo.clean", "cat"]);
        w.write(".git/info/attributes", "docs/a.ts filter=demo\n");
        w.write("docs/a.ts", FIRST);
    });
    assert_eq!(open(&doc), ["docs/a.ts"]);
    assert_eq!(listed(&doc), [("docs/a.ts", "M"), lost]);
    // Moved without telling Git: only the old name is known there.
    let doc = make(&|w| fs::rename(w.at("docs/a.ts"), w.at("docs/c.ts")).unwrap());
    assert_eq!(listed(&doc), [("docs/a.ts", "D")]);
}

#[test]
fn a_commit_that_changed_a_file_nobody_reads_stays_in_git_changes() {
    let w = Work::branch(|w| w.write("package-lock.json", large()));
    w.write(
        "package-lock.json",
        large().replace("\"1.0.7\"", "\"1.0.8\""),
    );
    w.commit(&["package-lock.json"]);
    // The same as HEAD, but not the same as the commit it is compared with.
    let wrong = look(
        "a lockfile that the branch changed",
        &w,
        Seen(3, "main", 2, 0),
    );
    assert_eq!(wrong, None);
    let (_, doc) = w.json(&["--json"]);
    assert_eq!(
        listed(&doc),
        [("package-lock.json", "M"), ("src/workspace.ts", "M")]
    );
}

#[test]
fn an_object_id_stands_for_its_own_content() {
    // A replace ref makes Git hand out other content for the same id.
    let file = "src/workspace.ts";
    for (name, replaced, by) in [
        (
            "the file of the branch",
            format!("HEAD:{file}"),
            format!("main:{file}"),
        ),
        (
            "the file of main",
            format!("main:{file}"),
            format!("HEAD:{file}"),
        ),
        ("the commit of main", "main".into(), "HEAD".into()),
    ] {
        let w = Work::branch(|_| {});
        let ids = [&replaced, &by].map(|name| w.git(&["rev-parse", name.as_str()]));
        w.git(&["replace", &ids[0], &ids[1]]);
        assert_eq!(look(name, &w, LOST), None);
    }
}

#[test]
fn an_open_file_is_compared_with_head_if_there_is_no_other_base() {
    // On disk the check is gone, and only a filter can tell whether that is an edit.
    let edited = || {
        let w = Work::new(|w| {
            w.filter("demo");
            w.write(".gitattributes", "src/workspace.ts filter=demo\n");
        });
        w.fixture("label_exit_twin", "src/workspace.ts");
        w
    };
    check(&[
        (
            "no default branch",
            &|| {
                let w = edited();
                w.git(&["symbolic-ref", "HEAD", "refs/heads/trunk"]);
                w.git(&["update-ref", "HEAD", "refs/heads/main"]);
                w.git(&["update-ref", "-d", "refs/heads/main"]);
                w
            },
            Seen(3, "HEAD", 1, 1),
        ),
        (
            "nothing in common with the default branch",
            &|| {
                let w = edited();
                w.leave_main();
                let empty = w.git(&["hash-object", "-t", "tree", "-w", "/dev/null"]);
                let other = w.git(&["commit-tree", &empty, "-m", "other"]);
                w.git(&["update-ref", "refs/heads/main", &other]);
                w
            },
            Seen(3, "HEAD", 1, 1),
        ),
    ]);
    // Without an open file there is nothing to compare, and that is said as before.
    let w = Work::new(|_| {});
    w.git(&["symbolic-ref", "HEAD", "refs/heads/trunk"]);
    w.git(&["update-ref", "HEAD", "refs/heads/main"]);
    w.git(&["update-ref", "-d", "refs/heads/main"]);
    let (code, doc) = w.json(&["--json"]);
    assert_eq!(code, Some(4));
    assert_eq!(
        doc["graph"]["counts"]["files_changed"]
            .as_u64()
            .unwrap_or(0),
        0
    );
}

#[test]
fn text_that_a_conversion_hides_is_never_called_the_same() {
    let call = "/* $Id: */ export const hidden = 1; /* $ */\n";
    let equal = |w: &Work, file: &str| {
        let hash = w.git(&["hash-object", file]);
        assert_eq!(
            hash,
            w.git(&["rev-parse", &format!("HEAD:{file}")]),
            "{file}"
        );
    };
    check(&[
        (
            // The object is small enough to be read, so it must not stand for this file.
            "a keyword that makes the file too large to be read",
            &|| {
                let w = Work::branch(|w| {
                    w.write(".gitattributes", "docs/*.ts ident\n");
                    w.write("docs/a.ts", "/* $Id$ */\nexport const a = 1;\n");
                });
                let hidden = "hidden(); ".repeat(120_000);
                w.write(
                    "docs/a.ts",
                    format!("/* $Id: */ {hidden}/* $ */\nexport const a = 1;\n"),
                );
                equal(&w, "docs/a.ts");
                w.git(&["add", "docs/a.ts"]);
                later(&w);
                w
            },
            Seen(3, "main", 2, 1),
        ),
        (
            // A checkout writes a whole object id. Anything else was put there by hand.
            "a keyword on disk that holds no object id",
            &|| {
                let w = Work::branch(|w| {
                    w.write(".gitattributes", "docs/*.ts ident\n");
                    w.write("docs/a.ts", "export const a = \"$Id$\";\n");
                });
                w.write("docs/a.ts", "export const a = \"$Id: 123abc $\";\n");
                equal(&w, "docs/a.ts");
                w
            },
            Seen(3, "main", 2, 1),
        ),
        (
            // Git reads two characters here, and every tool that expects UTF-8 reads one.
            "an encoding whose bytes are text in UTF-8 as well",
            &|| {
                let text = "export const a = \"\u{e9}\";\n";
                let w = Work::branch(|w| {
                    let rule = "docs/*.ts text working-tree-encoding=ISO-8859-1\n";
                    w.write(".gitattributes", rule);
                    w.write("docs/a.ts", text);
                });
                assert_ne!(w.git(&["show", "HEAD:docs/a.ts"]), text.trim_end());
                equal(&w, "docs/a.ts");
                w
            },
            Seen(3, "main", 2, 1),
        ),
        (
            "a keyword in another encoding",
            &|| {
                let wide = |text: &str| -> Vec<u8> {
                    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
                };
                let w = Work::branch(|w| {
                    let rule = "docs/*.ts text working-tree-encoding=UTF-16LE ident\n";
                    w.write(".gitattributes", rule);
                    w.write("docs/a.ts", wide("/* $Id$ */\nexport const a = 1;\n"));
                });
                w.write("docs/a.ts", wide(&format!("{call}export const a = 1;\n")));
                equal(&w, "docs/a.ts");
                w
            },
            Seen(3, "main", 2, 1),
        ),
    ]);
}

#[test]
fn a_copy_with_other_line_ends_does_not_start_git_for_each_file() {
    // As when a checkout of Windows is used from Linux: no attribute explains the line ends.
    let mut w = Work::branch(|w| {
        for n in 0..40 {
            w.write(
                &format!("docs/f{n}.ts"),
                format!("export const f{n} = {n};\n"),
            );
        }
    });
    for n in 0..40 {
        w.write(
            &format!("docs/f{n}.ts"),
            format!("export const f{n} = {n};\r\n"),
        );
    }
    let log = w.at(".git/calls").display().to_string();
    stand_in(&mut w, "cat-file", &format!("echo call >> '{log}'"));
    let (code, doc) = w.json(&["--json"]);
    assert_eq!((code, open(&doc).len()), (Some(3), 40));
    assert_eq!(doc["base"]["label"], "main");
    let calls = fs::read_to_string(log).unwrap().lines().count();
    assert!(calls < 10, "{calls} calls of cat-file");
}

#[test]
fn a_filter_is_trusted_to_the_index_and_never_run() {
    let filtered = || {
        let w = Work::branch(|w| {
            w.filter("demo");
            w.write(".gitattributes", "docs/*.ts filter=demo\n");
            w.write("docs/a.ts", "export const pointer = 1;\n");
        });
        w.checkout();
        assert!(
            fs::read_to_string(w.at("docs/a.ts"))
                .unwrap()
                .contains("REAL")
        );
        w
    };
    let undecided = Seen(3, "main", 2, 1);
    check(&[
        (
            "the index is younger than the file",
            &|| {
                let w = filtered();
                w.trust(&["docs/a.ts"]);
                w
            },
            LOST,
        ),
        (
            // Git reads the file again here, and without the program it differs.
            "the index is as young as the file",
            &|| {
                let w = filtered();
                young(&w, "docs/a.ts");
                w
            },
            undecided,
        ),
        (
            "touched after the index was written",
            &|| {
                let w = filtered();
                w.trust(&["docs/a.ts"]);
                w.age("docs/a.ts", 5);
                w
            },
            undecided,
        ),
        (
            "edited",
            &|| {
                let w = filtered();
                w.trust(&["docs/a.ts"]);
                w.write("docs/a.ts", "export const REAL = 12;\n");
                w
            },
            undecided,
        ),
        (
            // One program for all files is a filter as well, and nobody starts it here.
            "only a program for all files at once, touched later",
            &|| {
                let w = filtered();
                w.trust(&["docs/a.ts"]);
                for key in ["clean", "smudge", "required"] {
                    w.git(&["config", "--unset", &format!("filter.demo.{key}")]);
                }
                w.git(&["config", "filter.demo.process", "no-such-program"]);
                w.age("docs/a.ts", 5);
                w
            },
            undecided,
        ),
        (
            // Only the object is too large to be read, so the index cannot make them equal.
            "a program that makes a large object of a small file",
            &|| {
                let w = Work::branch(|w| {
                    w.write(".git/big", large());
                    w.git(&["config", "filter.demo.clean", "cat .git/big"]);
                    w.write(".gitattributes", "docs/*.ts filter=demo\n");
                    w.write("docs/a.ts", FIRST);
                });
                w.trust(&["docs/a.ts"]);
                w
            },
            undecided,
        ),
        (
            "Git was told not to look",
            &|| {
                let w = filtered();
                w.trust(&["docs/a.ts"]);
                w.git(&["update-index", "--assume-unchanged", "docs/a.ts"]);
                w.write("docs/a.ts", "export const REAL = 12;\n");
                w
            },
            undecided,
        ),
    ]);
}

#[test]
fn a_large_file_is_compared_without_being_read() {
    let with = |file: &'static str| Work::branch(move |w| w.write(file, large()));
    check(&[
        ("a lockfile", &|| with("package-lock.json"), LOST),
        ("a data file", &|| with("data/rows.json"), LOST),
        (
            // What `npm install` does when nothing is new.
            "written again with the same bytes",
            &|| {
                let w = with("package-lock.json");
                w.trust(&["package-lock.json"]);
                w.write("package-lock.json", large());
                w.age("package-lock.json", 5);
                w
            },
            LOST,
        ),
        (
            "edited",
            &|| {
                let w = with("package-lock.json");
                w.write("package-lock.json", format!("{}\n", large()));
                w
            },
            Seen(4, "HEAD", 1, 0),
        ),
        (
            "edited, and Git was told not to look",
            &|| {
                let w = with("data/rows.json");
                w.git(&["update-index", "--assume-unchanged", "data/rows.json"]);
                w.write("data/rows.json", format!("{}\n", large()));
                w
            },
            Seen(4, "HEAD", 1, 0),
        ),
    ]);
}

/// A commit `module` that the project records at `lib`. `checked_out` gives it a real history.
fn submodule(checked_out: bool) -> Work {
    let w = Work::branch(|w| {
        w.write(
            ".gitmodules",
            "[submodule \"lib\"]\n\tpath = lib\n\turl = ../lib\n\tignore = all\n",
        );
        w.git(&["config", "diff.ignoreSubmodules", "all"]);
        w.git(&["config", "submodule.lib.ignore", "all"]);
        fs::create_dir(w.at("lib")).unwrap();
        let id = if checked_out {
            module_commit(w, "one")
        } else {
            "1".repeat(40)
        };
        w.git(&["update-index", "--add", "--cacheinfo", "160000", &id, "lib"]);
    });
    assert!(w.git(&["ls-files", "--stage", "lib"]).starts_with("160000"));
    w
}

fn module_commit(w: &Work, text: &str) -> String {
    if !w.at("lib/.git").exists() {
        w.git_in("lib", &["init", "-q", "-b", "main"]);
    }
    w.write("lib/x.txt", text);
    w.git_in("lib", &["add", "x.txt"]);
    let tree = w.git_in("lib", &["write-tree"]);
    let id = w.git_in("lib", &["commit-tree", &tree, "-m", text]);
    w.git_in("lib", &["update-ref", "HEAD", &id]);
    id
}

#[test]
fn a_submodule_answers_for_itself() {
    let edited = Seen(4, "HEAD", 1, 0);
    let unknown = Seen(3, "main", 1, 1);
    check(&[
        ("an empty folder", &|| submodule(false), LOST),
        (
            "the recorded commit is checked out",
            &|| submodule(true),
            LOST,
        ),
        (
            // As in a hook: these name the project, not the submodule.
            "variables of the project are set",
            &|| {
                let mut w = submodule(true);
                w.env.push(("GIT_DIR", w.at(".git").display().to_string()));
                w.env
                    .push(("GIT_COMMON_DIR", w.at(".git").display().to_string()));
                w
            },
            LOST,
        ),
        (
            "moved, although every setting says to ignore it",
            &|| {
                let w = submodule(true);
                module_commit(&w, "two");
                w
            },
            edited,
        ),
        (
            "moved in the index, folder empty",
            &|| {
                let w = submodule(false);
                w.git(&[
                    "update-index",
                    "--cacheinfo",
                    "160000",
                    &"2".repeat(40),
                    "lib",
                ]);
                w
            },
            edited,
        ),
        (
            "the folder is gone",
            &|| {
                let w = submodule(false);
                fs::remove_dir(w.at("lib")).unwrap();
                w
            },
            edited,
        ),
        (
            "a link in its place",
            &|| {
                let w = submodule(false);
                fs::remove_dir(w.at("lib")).unwrap();
                symlink("src", w.at("lib")).unwrap();
                w
            },
            edited,
        ),
        (
            // Behind the link is an empty folder, as if nothing had happened. Git ignores
            // the link itself, so only the submodule can tell.
            "a link in the place of the folder above it",
            &|| {
                let w = Work::branch(|w| {
                    fs::create_dir_all(w.at("mods/lib")).unwrap();
                    let id = "1".repeat(40);
                    let entry = ["--cacheinfo", "160000", &id, "mods/lib"];
                    w.git(&[&["update-index", "--add"], &entry[..]].concat());
                });
                w.write(".git/info/exclude", "/mods\n");
                fs::rename(w.at("mods"), w.at(".git/mods")).unwrap();
                symlink(".git/mods", w.at("mods")).unwrap();
                w
            },
            Seen(4, "HEAD", 0, 0),
        ),
        (
            "files, but no repository",
            &|| {
                let w = submodule(false);
                w.write("lib/x.txt", "x");
                w
            },
            unknown,
        ),
        (
            "its repository cannot be read",
            &|| {
                let w = submodule(false);
                w.write("lib/.git", "gitdir: ../nowhere\n");
                w
            },
            unknown,
        ),
    ]);
    let w = submodule(true);
    module_commit(&w, "two");
    assert_eq!(listed(&w.json(&["--json"]).1), [("lib", "M")]);
}

#[test]
fn no_filter_of_a_submodule_runs() {
    let w = submodule(true);
    w.write("lib/.gitattributes", "*.txt filter=own\n");
    w.git_in("lib", &["add", ".gitattributes"]);
    let id = module_commit(&w, "one");
    w.git(&["update-index", "--cacheinfo", "160000", &id, "lib"]);
    w.commit_index();
    let mark = w.at(".git/marker");
    let program = format!("touch '{}'; cat", mark.display());
    w.git_in("lib", &["config", "filter.own.clean", &program]);
    let touched = SystemTime::now() - Duration::from_secs(500);
    let file = fs::File::options()
        .write(true)
        .open(w.at("lib/x.txt"))
        .unwrap();
    file.set_modified(touched).unwrap();
    // An edit of the project itself, so that every call is made.
    w.write(
        "src/db.ts",
        fs::read_to_string(w.at("src/db.ts")).unwrap() + "\n",
    );
    let forms: [&[&str]; 4] = [&["--json"], &[], &["check"], &["check", "main"]];
    // The setting of the project may ask Git to look into the submodule.
    for ignore in ["all", "none"] {
        w.git(&["config", "submodule.lib.ignore", ignore]);
        for args in forms {
            let out = w.veryn(args);
            assert!(
                matches!(out.status.code(), Some(0 | 3 | 4)),
                "{ignore} {args:?} {out:?}"
            );
            assert!(
                !mark.exists(),
                "ignore={ignore}: the filter of the submodule ran for {args:?}"
            );
        }
    }
    // Control: without the option Git would run it.
    w.git(&[
        "-c",
        "diff.ignoreSubmodules=none",
        "-c",
        "submodule.lib.ignore=none",
        "diff-files",
    ]);
    assert!(mark.exists(), "the filter is not in use");
}

#[test]
fn files_outside_a_sparse_checkout_keep_their_recorded_content() {
    let sparse = |flags: &'static [&'static str]| {
        let w = Work::branch(|w| {
            w.write("docs/a.ts", FIRST);
            w.write("docs/deep/b.ts", OTHER);
        });
        w.git(&[&["sparse-checkout", "set"], flags].concat());
        assert!(!w.at("docs/a.ts").exists());
        w
    };
    check(&[
        ("cone", &|| sparse(&["--cone", "src"]), LOST),
        (
            "sparse index",
            &|| sparse(&["--cone", "--sparse-index", "src"]),
            LOST,
        ),
        (
            // Git writes both flags together as another letter.
            "cone, and Git was told not to look as well",
            &|| {
                let w = sparse(&["--cone", "src"]);
                w.git(&["update-index", "--assume-unchanged", "docs/a.ts"]);
                assert!(w.git(&["ls-files", "-v", "docs/a.ts"]).starts_with("s "));
                w
            },
            LOST,
        ),
        (
            // The index is ahead of HEAD, and the file is not on disk.
            "a staged change outside",
            &|| {
                let w = sparse(&["--cone", "src"]);
                let id = w.git(&["hash-object", "-w", "src/auth.ts"]);
                w.git(&["update-index", "--cacheinfo", "100644", &id, "docs/a.ts"]);
                w.git(&["update-index", "--skip-worktree", "docs/a.ts"]);
                w
            },
            Seen(KEPT, "HEAD", 1, 0),
        ),
        (
            "removed without the flag",
            &|| {
                let w = Work::branch(|w| w.write("docs/a.ts", FIRST));
                w.git(&["update-index", "--assume-unchanged", "docs/a.ts"]);
                fs::remove_file(w.at("docs/a.ts")).unwrap();
                w
            },
            Seen(KEPT, "HEAD", 1, 0),
        ),
        (
            "an edited file that has the flag",
            &|| {
                let w = Work::branch(|w| w.write("docs/a.ts", FIRST));
                w.git(&["update-index", "--skip-worktree", "docs/a.ts"]);
                w.write("docs/a.ts", OTHER);
                w
            },
            Seen(KEPT, "HEAD", 1, 0),
        ),
        (
            // No attribute file on disk: only the index knows why the bytes differ.
            "the attributes are outside as well",
            &|| {
                let w = Work::branch(|w| {
                    w.write(".gitattributes", "docs/*.ts text eol=crlf\n");
                    w.write("docs/a.ts", FIRST);
                });
                w.checkout();
                w.git(&["update-index", "--skip-worktree", ".gitattributes"]);
                fs::remove_file(w.at(".gitattributes")).unwrap();
                w
            },
            Seen(3, "main", 2, 1),
        ),
    ]);
}

#[test]
fn a_partial_clone_with_missing_objects_is_compared_with_main() {
    let w = Work::branch(|w| w.write("docs/a.ts", FIRST));
    for key in ["uploadpack.allowFilter", "uploadpack.allowAnySHA1InWant"] {
        w.git(&["config", key, "true"]);
    }
    w.git(&["symbolic-ref", "HEAD", "refs/heads/main"]);
    let url = format!("file://{}", w.repo.0.display());
    let clone = [
        "clone",
        "-q",
        "--filter=blob:none",
        "--sparse",
        &url,
        ".git/copy",
    ];
    w.git(&clone);
    w.git_in(".git/copy", &["sparse-checkout", "set", "--cone", "src"]);
    w.git_in(".git/copy", &["checkout", "-q", "feature"]);
    let run = |args: &[&str]| {
        let mut command = w.command(env!("CARGO_BIN_EXE_veryn"));
        command.current_dir(w.at(".git/copy")).args(args);
        command.output().unwrap()
    };
    let out = run(&["--json"]);
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(out.status.code(), Some(3), "{doc}");
    assert_eq!(doc["base"]["label"], "origin/HEAD");
    assert_eq!(doc["graph"]["counts"]["files_changed"], 1);
    // The object is not here, so the file cannot count as read.
    let missing = doc["guard"].as_array().unwrap().iter();
    let missing = missing.filter(|row| row["path"] == "docs/a.ts" && row["reason"] == "not_read");
    assert_eq!(missing.count(), 2);
    assert_eq!(run(&["--agent"]).status.code(), Some(3));
}

#[test]
fn every_file_name_gets_its_own_answer() {
    let names = [
        "docs/\"a\".ts",
        "docs/a.ts",
        "docs/b\r",
        "docs/b",
        "docs/c\nd.ts",
        "docs/ e .ts",
        "docs/f\tg.ts",
        "docs/\u{e4}\u{f6}.ts",
        "\"h\".ts",
    ];
    let w = Work::branch(|w| {
        w.write(
            ".gitattributes",
            "docs/** text eol=crlf\n*.ts text eol=crlf\n",
        );
        for (n, name) in names.iter().enumerate() {
            w.write(name, format!("export const name{n} = {n};\n"));
        }
    });
    w.checkout();
    let wrong = look("odd names", &w, LOST);
    assert_eq!(wrong, None);
    // Each name is staged with an edit and then taken back on disk.
    let restored: Vec<_> = names
        .iter()
        .map(|name| fs::read(w.at(name)).unwrap())
        .collect();
    for name in names {
        w.write(name, "export const staged = 1;\r\n");
    }
    w.git(&["add", "-A"]);
    for (name, bytes) in names.iter().zip(&restored) {
        w.write(name, bytes);
    }
    let wrong = look("staged, then taken back", &w, LOST);
    assert_eq!(wrong, None);
    w.git(&["read-tree", "HEAD"]);
    // One of them is edited: only that one counts. The analysis of permissions
    // does not index every name here, so this run is never complete.
    w.write(names[4], "export const edited = 1;\r\n");
    let wrong = look("one of them edited", &w, Seen(4, "HEAD", 1, 0));
    assert_eq!(wrong, None);
}

#[test]
fn a_real_edit_keeps_the_last_commit_as_the_base() {
    let edited = Seen(KEPT, "HEAD", 1, 0);
    let docs = |rule: &'static str, text: &'static str| {
        let w = Work::branch(|w| {
            w.write(".gitattributes", rule);
            w.write("docs/a.ts", text);
        });
        w.checkout();
        w
    };
    check(&[
        (
            // The other files of the project are converted too, and do not count.
            "one edit in a project with CRLF",
            &|| {
                let w = docs("*.ts text eol=crlf\n", FIRST);
                w.write("docs/a.ts", crlf(OTHER));
                w
            },
            edited,
        ),
        (
            "ident, edited outside the keyword",
            &|| {
                let w = docs("docs/*.ts ident\n", "// $Id$\nexport const a = 1;\n");
                w.write("docs/a.ts", "// $Id$\nexport const a = 2;\n");
                w
            },
            edited,
        ),
        (
            // The hash is equal, because Git drops everything inside the keyword.
            // Nobody can call that the same, and the run is not clean.
            "ident, code inside the keyword",
            &|| {
                let w = docs("docs/*.ts ident\n", "/* $Id$ */\nexport const a = 1;\n");
                let text = "/* $Id: */ export const hidden = 1; /* $ */\nexport const a = 1;\n";
                w.write("docs/a.ts", text);
                let hash = w.git(&["hash-object", "docs/a.ts"]);
                assert_eq!(hash, w.git(&["rev-parse", "HEAD:docs/a.ts"]));
                w
            },
            Seen(3, "main", 2, 1),
        ),
        (
            "line ends changed without an attribute",
            &|| {
                let w = docs("", FIRST);
                w.write("docs/a.ts", crlf(FIRST));
                w
            },
            Seen(3, "main", 2, 1),
        ),
        (
            // The index has another text, and only the line ends differ from HEAD.
            "another text is staged, and the disk has HEAD with other line ends",
            &|| {
                let w = docs("", FIRST);
                w.write("docs/a.ts", OTHER);
                w.git(&["add", "docs/a.ts"]);
                w.write("docs/a.ts", crlf(FIRST));
                w
            },
            Seen(3, "main", 2, 1),
        ),
        (
            // Only the line ends differ from the index, and no attribute explains them.
            "a staged edit, saved with other line ends",
            &|| {
                let w = docs("", FIRST);
                w.write("docs/a.ts", OTHER);
                w.git(&["add", "docs/a.ts"]);
                w.write("docs/a.ts", crlf(OTHER));
                w
            },
            Seen(3, "main", 2, 1),
        ),
        (
            "a folder in the place of a file",
            &|| {
                let w = docs("", FIRST);
                fs::remove_file(w.at("docs/a.ts")).unwrap();
                fs::create_dir(w.at("docs/a.ts")).unwrap();
                w
            },
            Seen(4, "HEAD", 1, 0),
        ),
        (
            "Git was told not to look",
            &|| {
                let w = docs("docs/*.ts text eol=crlf\n", FIRST);
                w.git(&["update-index", "--assume-unchanged", "docs/a.ts"]);
                w.write("docs/a.ts", crlf(OTHER));
                w
            },
            edited,
        ),
        (
            "same size, same time, and the change time is not trusted",
            &|| {
                let w = docs("", FIRST);
                w.git(&["config", "core.trustctime", "false"]);
                w.git(&["config", "core.checkStat", "minimal"]);
                w.trust(&["docs/a.ts"]);
                let time = w.at("docs/a.ts").metadata().unwrap().modified().unwrap();
                // Git compares whole seconds.
                thread::sleep(Duration::from_millis(1_100));
                w.write("docs/a.ts", FIRST.replace("first", "FIRST"));
                let file = fs::File::options().write(true).open(w.at("docs/a.ts"));
                file.unwrap().set_modified(time).unwrap();
                w
            },
            edited,
        ),
        (
            "a new file that is only announced",
            &|| {
                let w = docs("", FIRST);
                w.write("docs/new.ts", OTHER);
                w.git(&["add", "-N", "docs/new.ts"]);
                w
            },
            edited,
        ),
        (
            "a staged edit",
            &|| {
                let w = docs("docs/*.ts text eol=crlf\n", FIRST);
                w.write("docs/a.ts", crlf(OTHER));
                w.git(&["add", "docs/a.ts"]);
                w
            },
            edited,
        ),
        (
            "an untracked file",
            &|| {
                let w = docs("*.ts text eol=crlf\n", FIRST);
                w.write("docs/new.ts", OTHER);
                w
            },
            edited,
        ),
        (
            // The hash follows the link and is equal.
            "a link to a file with the same text",
            &|| {
                let w = docs("", FIRST);
                w.write(".git/twin.ts", FIRST);
                fs::remove_file(w.at("docs/a.ts")).unwrap();
                symlink("../.git/twin.ts", w.at("docs/a.ts")).unwrap();
                w
            },
            Seen(4, "HEAD", 1, 0),
        ),
        (
            // The same hash as the link in HEAD, but another kind of file.
            "a link that was staged as a file, and holds its target again",
            &|| {
                let w = Work::branch(|w| {
                    w.write("docs/a.ts", FIRST);
                    symlink("a.ts", w.at("docs/link.ts")).unwrap();
                });
                fs::remove_file(w.at("docs/link.ts")).unwrap();
                w.write("docs/link.ts", OTHER);
                w.git(&["add", "docs/link.ts"]);
                w.write("docs/link.ts", "a.ts");
                let hash = w.git(&["hash-object", "docs/link.ts"]);
                assert_eq!(hash, w.git(&["rev-parse", "HEAD:docs/link.ts"]));
                w
            },
            Seen(4, "HEAD", 1, 0),
        ),
        (
            "a file that holds the target of a link",
            &|| {
                let w = Work::branch(|w| {
                    w.write("docs/a.ts", FIRST);
                    symlink("a.ts", w.at("docs/link.ts")).unwrap();
                });
                fs::remove_file(w.at("docs/link.ts")).unwrap();
                w.write("docs/link.ts", "a.ts");
                w
            },
            Seen(4, "HEAD", 1, 0),
        ),
    ]);
}

/// A `git` that fails, or loses one line, when it is asked for `command`.
fn stand_in(w: &mut Work, command: &str, answer: &str) {
    let path = std::env::var_os("PATH").unwrap();
    let real = std::env::split_paths(&path)
        .map(|dir| dir.join("git"))
        .find(|file| file.is_file())
        .unwrap();
    let script = format!(
        "#!/bin/sh\nfor word in \"$@\"; do\n  if [ \"$word\" = {command} ]; then {answer}; fi\ndone\nexec '{0}' \"$@\"\n",
        real.display()
    );
    let script = script.replace("REAL_GIT", &format!("'{}'", real.display()));
    w.write(".git/bin/git", script);
    fs::set_permissions(w.at(".git/bin/git"), fs::Permissions::from_mode(0o755)).unwrap();
    let paths = [w.at(".git/bin")]
        .into_iter()
        .chain(std::env::split_paths(&path));
    let paths = std::env::join_paths(paths).unwrap();
    w.env.push(("PATH", paths.into_string().unwrap()));
}

/// A `git` that writes down every listing. As soon as it has answered one that asks for `word`,
/// it changes the index, as another program could do at that moment.
fn change_after(w: &mut Work, word: &str, change: &str) {
    let log = w.at(".git/listings");
    let answer = format!(
        "REAL_GIT \"$@\"; code=$?; \
         case \"$*\" in *--stage*|*--others*) echo \"$*\" >> '{0}';; esac; \
         case \"$*\" in *{word}*) REAL_GIT {change} > '{0}.change' 2>&1;; esac; \
         exit $code",
        log.display()
    );
    stand_in(w, "ls-files", &answer);
}

/// The fields of two reports that are not equal.
fn differences(one: &Output, other: &Output) -> Vec<String> {
    let doc = |out: &Output| serde_json::from_slice::<Value>(&out.stdout);
    let (Ok(one), Ok(other)) = (doc(one), doc(other)) else {
        return vec!["no report".into()];
    };
    let (one, other) = (one.as_object().unwrap(), other.as_object().unwrap());
    let keys: BTreeSet<_> = one.keys().chain(other.keys()).collect();
    keys.into_iter()
        .filter(|key| one.get(*key) != other.get(*key))
        .cloned()
        .collect()
}

/// A new file without its permission check lies in the folder all the time. Between two answers
/// of Git it could move from the untracked files to the index or back, and be in neither.
#[test]
fn a_new_file_is_found_while_the_index_changes() {
    let text = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/ts/label_exit_twin/src/workspace.ts");
    let text = fs::read(text).unwrap();
    let row = |(word, change, staged): (&str, &str, bool), branch: bool, form: &str| {
        let mut w = Work::new(|_| {});
        if branch {
            w.leave_main();
        }
        let harmless = fs::read_to_string(w.at("src/db.ts")).unwrap() + "\n";
        w.write("src/db.ts", harmless);
        if branch {
            w.commit(&["src/db.ts"]);
        }
        w.write("src/extra.ts", &text);
        if staged {
            w.git(&["add", "src/extra.ts"]);
        }
        let recorded = |w: &Work| !w.git(&["ls-files", "src/extra.ts"]).is_empty();
        assert_eq!(recorded(&w), staged);
        let quiet = w.veryn(&[form]);
        assert_eq!(quiet.status.code(), Some(3), "{quiet:?}");
        change_after(&mut w, word, change);
        let out = w.veryn(&[form]);

        let mut wrong = Vec::new();
        if out.status.code() != quiet.status.code() {
            wrong.push(format!("the exit code is {:?}", out.status.code()));
        }
        if form == "--json" {
            // Only the later question about the last commit sees the change.
            let differ = differences(&quiet, &out);
            if differ != ["git_changes"] {
                wrong.push(format!("the reports differ in {differ:?}"));
            }
        } else if out.stdout != quiet.stdout {
            let text = String::from_utf8_lossy(&out.stdout);
            wrong.push(format!("the text is {text:?}"));
        }
        // Without these two the row has tried nothing.
        let listings = fs::read_to_string(w.at(".git/listings")).unwrap_or_default();
        if listings.lines().count() != 1 {
            wrong.push(format!("the listings are {listings:?}"));
        }
        if recorded(&w) == staged {
            wrong.push("the index has not changed".into());
        }
        let place = if branch { "a branch" } else { "an edit" };
        (!wrong.is_empty()).then(|| format!("{change}, {place}, {form}: {}", wrong.join("; ")))
    };
    let failures: Vec<_> = thread::scope(|scope| {
        let mut runs = Vec::new();
        for change in [
            ("--stage", "add src/extra.ts", false),
            ("--others", "rm --cached src/extra.ts", true),
        ] {
            for branch in [true, false] {
                for form in ["--json", "--agent"] {
                    runs.push(scope.spawn(move || row(change, branch, form)));
                }
            }
        }
        runs.into_iter()
            .filter_map(|run| run.join().expect("a row stopped"))
            .collect()
    });
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

/// Path and change of every changed file on the map.
fn on_the_map(doc: &Value) -> BTreeSet<(String, String)> {
    let nodes = doc["graph"]["nodes"].as_array().unwrap().iter();
    let text = |value: &Value| value.as_str().unwrap().to_owned();
    nodes
        .filter(|node| node["change"] != "none")
        .map(|node| (text(&node["path"]), text(&node["change"])))
        .collect()
}

#[test]
fn a_file_is_known_or_new_whatever_its_name_looks_like() {
    // The last name is a whole row of the index, and that row names another file.
    let names = |kind: &str, digit: &str| {
        [
            format!("tab\t{kind}.ts"),
            format!("line\n{kind}.ts"),
            format!("? {kind}.ts"),
            format!("H 100644 {kind}.ts"),
            format!("H 100644 {} 0\tsrc/auth.ts", digit.repeat(40)),
        ]
    };
    let (known, new) = (names("known", "1"), names("new", "2"));
    let w = Work::new(|w| known.iter().for_each(|name| w.write(name, FIRST)));
    for name in known.iter().chain(&new) {
        w.write(name, OTHER);
    }
    let (_, doc) = w.json(&["--json"]);
    let wanted = known.map(|name| (name, "modified".to_owned()));
    let wanted = wanted
        .into_iter()
        .chain(new.map(|name| (name, "added".to_owned())));
    assert_eq!(on_the_map(&doc), wanted.collect());
}

#[test]
fn an_ignored_file_counts_only_if_the_index_holds_it() {
    let w = Work::new(|w| {
        w.write(".gitignore", "*.local.ts\n");
        w.write("src/.gitignore", "inner.ts\n");
        w.write("src/known.local.ts", FIRST);
        w.git(&["add", "--force", "src/known.local.ts"]);
    });
    w.write(".git/info/exclude", "clone.ts\n");
    w.write(".git/home/.config/git/ignore", "home.ts\n");
    for name in ["known.local", "new", "new.local", "inner", "clone", "home"] {
        w.write(&format!("src/{name}.ts"), OTHER);
    }
    let (_, doc) = w.json(&["--json"]);
    let wanted = [("src/known.local.ts", "modified"), ("src/new.ts", "added")];
    let wanted = wanted.map(|(name, change)| (name.to_owned(), change.to_owned()));
    assert_eq!(on_the_map(&doc), BTreeSet::from(wanted));
}

#[test]
fn an_unmerged_index_is_refused_also_beside_a_new_file() {
    let w = Work::new(|w| w.write("docs/a.ts", FIRST));
    let base = w.git(&["write-tree"]);
    let [theirs, ours] = [OTHER, "export const fourth = 4;\n"].map(|text| {
        w.write("docs/a.ts", text);
        w.git(&["add", "docs/a.ts"]);
        w.git(&["write-tree"])
    });
    w.git(&["read-tree", "-i", "-m", &base, &ours, &theirs]);
    assert_eq!(w.git(&["ls-files", "--unmerged"]).lines().count(), 3);
    w.write("docs/new.ts", OTHER);
    let forms: [&[&str]; 5] = [
        &["--json"],
        &["--agent"],
        &[],
        &["check"],
        &["check", "--staged"],
    ];
    for args in forms {
        let out = w.veryn(args);
        assert_eq!(out.status.code(), Some(1), "{args:?} {out:?}");
        let error = String::from_utf8(out.stderr).unwrap();
        assert!(
            error.contains("resolve conflicts before"),
            "{args:?} {error}"
        );
    }
}

#[test]
fn an_unknown_answer_neither_hides_the_branch_nor_passes_as_clean() {
    let ends = |text: &'static str| {
        let w = Work::branch(|w| {
            w.write(".gitattributes", "docs/* text eol=crlf\n");
            w.write("docs/a.ts", text);
        });
        w.checkout();
        w
    };
    let failing = |command: &'static str, answer: &'static str, file: &'static str| {
        let mut w = Work::branch(|w| {
            w.write(".gitattributes", "docs/* text eol=crlf\n");
            w.write("docs/a.ts", FIRST);
            w.write("docs/b.ts", OTHER);
            w.write("docs/rows.json", large());
        });
        w.checkout();
        if !file.is_empty() {
            w.write(file, crlf("export const edited = 1;\n"));
        }
        stand_in(&mut w, command, answer);
        w
    };
    check(&[
        (
            "hash-object fails",
            &|| failing("hash-object", "exit 1", ""),
            // The large file is settled by the index before anything is hashed.
            Seen(3, "main", 3, 2),
        ),
        (
            "hash-object answers for one name less",
            &|| failing("hash-object", "REAL_GIT \"$@\" | sed 1d; exit 0", ""),
            Seen(3, "main", 3, 2),
        ),
        (
            "hash-object answers with something else",
            &|| {
                let answer = "REAL_GIT \"$@\" | sed s/^./x/; exit 0";
                failing("hash-object", answer, "docs/a.ts")
            },
            Seen(3, "main", 3, 2),
        ),
        (
            // Only the index knows a filtered file, and it gives no answer.
            "diff-files fails for a filtered file",
            &|| {
                let mut w = Work::branch(|w| {
                    w.filter("demo");
                    w.write(".gitattributes", "docs/*.ts filter=demo\n");
                    w.write("docs/a.ts", "export const pointer = 1;\n");
                });
                w.checkout();
                w.trust(&["docs/a.ts"]);
                w.write("docs/a.ts", "export const REAL = 12;\n");
                stand_in(&mut w, "diff-files", "exit 1");
                w
            },
            Seen(3, "main", 2, 1),
        ),
        (
            // The bytes differ, but no answer says that this is an edit.
            "diff-files fails",
            &|| failing("diff-files", "exit 1", "docs/a.ts"),
            Seen(3, "main", 2, 1),
        ),
        (
            "check-attr fails for the filters",
            &|| failing("working-tree-encoding", "exit 1", ""),
            Seen(3, "main", 3, 3),
        ),
        (
            "a file that cannot be opened",
            &|| {
                let w = ends(FIRST);
                fs::set_permissions(w.at("docs/a.ts"), fs::Permissions::from_mode(0o0)).unwrap();
                assert!(
                    fs::read(w.at("docs/a.ts")).is_err(),
                    "run the tests without root"
                );
                w
            },
            Seen(3, "main", 2, 1),
        ),
        (
            // Git would refuse to hash any file together with this one.
            "a large file that cannot be opened, and one with other line ends",
            &|| {
                let w = Work::branch(|w| {
                    w.write(".gitattributes", "docs/* text eol=crlf\n");
                    w.write("docs/a.ts", FIRST);
                    w.write("docs/rows.json", large());
                });
                w.checkout();
                w.trust(&["docs/a.ts", "docs/rows.json"]);
                // Git compares whole seconds.
                thread::sleep(Duration::from_millis(1_100));
                fs::set_permissions(w.at("docs/rows.json"), fs::Permissions::from_mode(0o0))
                    .unwrap();
                w
            },
            Seen(3, "main", 1, 1),
        ),
        (
            "a folder that cannot be opened, with a file and a link",
            &|| {
                let w = Work::branch(|w| {
                    w.write("docs/a.ts", FIRST);
                    symlink("a.ts", w.at("docs/link.ts")).unwrap();
                });
                fs::set_permissions(w.at("docs"), fs::Permissions::from_mode(0o0)).unwrap();
                w
            },
            // A link is open as well, but it never counts as a changed file.
            Seen(3, "main", 2, 2),
        ),
        (
            "a folder that cannot be opened, with a submodule",
            &|| {
                let w = Work::branch(|w| {
                    fs::create_dir_all(w.at("docs/lib")).unwrap();
                    let id = "1".repeat(40);
                    let entry = ["--cacheinfo", "160000", &id, "docs/lib"];
                    w.git(&[&["update-index", "--add"], &entry[..]].concat());
                });
                fs::set_permissions(w.at("docs"), fs::Permissions::from_mode(0o0)).unwrap();
                w
            },
            Seen(3, "main", 1, 1),
        ),
    ]);
}

#[test]
fn an_open_file_alone_makes_the_result_incomplete() {
    let make = |old: bool| {
        // Nothing is wrong on this branch: without the open file the exit code is 0.
        let w = Work::new(|w| {
            w.filter("demo");
            w.write(".gitattributes", "docs/*.ts filter=demo\n");
            w.write("docs/a.ts", "export const pointer = 1;\n");
        });
        w.checkout();
        w.trust(&["docs/a.ts"]);
        w.leave_main();
        w.write(
            "src/db.ts",
            fs::read_to_string(w.at("src/db.ts")).unwrap() + "\n",
        );
        w.commit(&["src/db.ts"]);
        w.trust(&["docs/a.ts"]);
        if old {
            w.age("docs/a.ts", 5);
        }
        w
    };
    check(&[
        ("trusted", &|| make(false), Seen(0, "main", 1, 0)),
        ("touched", &|| make(true), Seen(4, "main", 2, 1)),
    ]);
    let w = make(true);
    let (_, doc) = w.json(&["--json"]);
    assert_eq!(open(&doc), ["docs/a.ts"]);
    assert_eq!(doc["skipped"], 1);
    let short = String::from_utf8(w.veryn(&[]).stdout).unwrap();
    assert!(
        !short.contains("no changes") && !short.contains("nothing to flag"),
        "{short}"
    );
}

#[test]
fn with_a_reference_only_the_differences_of_the_content_count() {
    let w = Work::branch(|w| {
        w.write(".gitattributes", "*.ts text eol=crlf\n");
        w.write("docs/a.ts", FIRST);
    });
    w.checkout();
    let look = |files: u64, code: i32| {
        let (exit, doc) = w.json(&["check", "main", "--json"]);
        assert_eq!(exit, Some(code), "{doc}");
        assert_eq!(doc["graph"]["counts"]["files_changed"], files);
        let changes = doc["git_changes"].as_array().unwrap().len() as u64;
        assert_eq!(changes, files, "{doc}");
    };
    look(1, 3);
    w.write("docs/a.ts", crlf(OTHER));
    look(2, 3);
    // Staged and then taken back: the disk counts.
    w.git(&["add", "docs/a.ts"]);
    w.write("docs/a.ts", crlf(FIRST));
    look(1, 3);
}

#[test]
fn a_change_that_is_not_read_still_counts() {
    let clean = |extra: &dyn Fn(&Work)| {
        let w = Work::new(|w| {
            w.write("package-lock.json", large());
            fs::create_dir(w.at("lib")).unwrap();
            let id = module_commit(w, "one");
            w.git(&["update-index", "--add", "--cacheinfo", "160000", &id, "lib"]);
        });
        w.git(&["config", "diff.ignoreSubmodules", "all"]);
        extra(&w);
        w
    };
    for (path, extra) in [
        (
            "package-lock.json",
            &(|w: &Work| w.write("package-lock.json", large() + "\n")) as &dyn Fn(&Work),
        ),
        ("lib", &|w: &Work| drop(module_commit(w, "two"))),
    ] {
        let w = clean(extra);
        let (code, doc) = w.json(&["--json"]);
        assert_eq!(code, Some(4), "{path}");
        assert_eq!(doc["graph"]["counts"]["files_changed"], 1, "{path}");
        let changes = doc["git_changes"].as_array().unwrap();
        assert_eq!(changes.len(), 1, "{path}: {changes:?}");
        assert_eq!(changes[0]["path"], path);
        assert_eq!(changes[0]["status"], "M");
    }
}

#[test]
fn no_filter_program_runs_and_the_index_is_only_read() {
    let forms: [&[&str]; 9] = [
        &[],
        &["--agent"],
        &["--json"],
        &["why"],
        &["check"],
        &["check", "--json"],
        &["check", "--for-agent", "main"],
        &["check", "--staged"],
        &["check", "main", "--json"],
    ];
    // Where the filter is configured, its name and its kind.
    let rows = [
        ("--local", "demo", "clean"),
        ("--local", "demo", "process"),
        ("--global", "demo", "clean"),
        ("--global", "demo", "process"),
        ("--local", "a=b.c", "clean"),
        ("--global", "a=b.c", "process"),
    ];
    thread::scope(|scope| {
        for (place, name, kind) in rows {
            scope.spawn(move || {
                let mark = |w: &Work| w.at(".git/marker");
                let w = Work::branch(|w| {
                    w.write("docs/a.ts", FIRST);
                    w.write("docs/gone.ts", OTHER);
                });
                // Also for the copies that the histogram compares.
                w.write(
                    ".git/home/.config/git/attributes",
                    format!("*.ts filter={name}\n"),
                );
                w.write(
                    ".git/hooks/post-index-change",
                    format!("#!/bin/sh\ntouch '{}'\n", mark(&w).display()),
                );
                fs::set_permissions(
                    w.at(".git/hooks/post-index-change"),
                    fs::Permissions::from_mode(0o755),
                )
                .unwrap();
                w.trust(&["src/auth.ts", "docs/a.ts"]);
                // An edit, a touched file, and a rename whose content Git has to look at.
                w.write("docs/a.ts", FIRST.replace("second", "edited"));
                w.git(&["update-index", "--force-remove", "docs/gone.ts"]);
                fs::rename(w.at("docs/gone.ts"), w.at("docs/moved.ts")).unwrap();
                w.git(&["add", "docs/moved.ts"]);
                w.age("docs/moved.ts", 3);
                w.age("src/auth.ts", 3);
                let program = format!("touch '{}'; cat", mark(&w).display());
                w.git(&["config", place, &format!("filter.{name}.{kind}"), &program]);
                w.git(&["config", place, &format!("filter.{name}.required"), "true"]);
                let _ = fs::remove_file(mark(&w));
                let index = fs::read(w.at(".git/index")).unwrap();
                for args in forms {
                    let out = w.veryn(args);
                    assert!(
                        matches!(out.status.code(), Some(0 | 3 | 4)),
                        "{args:?} {out:?}"
                    );
                    assert!(
                        !mark(&w).exists(),
                        "{place} {name} {kind}: a program ran for {args:?}"
                    );
                    assert_eq!(index, fs::read(w.at(".git/index")).unwrap(), "{args:?}");
                }
                // The calls did not fail for want of the required program.
                let (_, doc) = w.json(&["check", "HEAD", "--json"]);
                let changes = doc["git_changes"].to_string();
                assert!(
                    changes.contains("docs/a.ts") && changes.contains("R100"),
                    "{changes}"
                );
                // Control: Git itself runs it, or the rows above prove nothing.
                let _ = w
                    .command("git")
                    .args(["diff", "--stat"])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
                assert!(
                    mark(&w).exists(),
                    "{place} {name} {kind}: the filter is not in use"
                );
            });
        }
    });
}

#[test]
fn a_program_that_only_a_checkout_uses_does_not_run() {
    // Only the bytes that a checkout writes can prove this file, so Git is asked for them.
    let mixed = b"export const a = 1;\r\nexport const b = 2;\n";
    let w = stored("docs/*.ts text eol=crlf filter=demo\n", mixed);
    let mark = w.at(".git/marker");
    let program = format!("touch '{}'; cat", mark.display());
    w.git(&["config", "filter.demo.smudge", &program]);
    w.git(&["config", "filter.demo.required", "true"]);
    assert_eq!(look("only a program for the checkout", &w, LOST), None);
    assert!(!mark.exists(), "the program ran");
    // Control: Git itself runs it for the same question.
    w.git(&["cat-file", "--filters", "HEAD:docs/a.ts"]);
    assert!(mark.exists(), "the program is not in use");
}

#[test]
fn a_repository_that_cannot_be_read_is_not_compared_as_a_folder() {
    let forms: [&[&str]; 6] = [
        &["check"],
        &["check", "--json"],
        &["--agent"],
        &["--json"],
        &[],
        &["why"],
    ];
    let refused = |name: &str, w: &Work, reason: &str| {
        for args in forms {
            let out = w.veryn(args);
            assert_eq!(out.status.code(), Some(1), "{name} {args:?} {out:?}");
            let error = String::from_utf8(out.stderr).unwrap();
            assert_eq!(error.lines().count(), 1, "{name}: {error}");
            assert!(error.contains(reason), "{name}: {error}");
        }
    };
    let mut w = Work::new(|_| {});
    w.env = vec![("PATH", String::new())];
    refused("no program", &w, "Git is not installed");
    w.env = vec![("GIT_TEST_ASSUME_DIFFERENT_OWNER", "1".into())];
    refused("another owner", &w, "another user owns it");
    w.env.clear();
    let head = fs::read(w.at(".git/HEAD")).unwrap();
    for text in ["", "nonsense\n"] {
        w.write(".git/HEAD", text);
        refused("a damaged HEAD", &w, "Git cannot read this repository");
    }
    w.write(".git/HEAD", "1".repeat(40));
    refused(
        "HEAD without an object",
        &w,
        "HEAD does not name a readable commit",
    );
    w.write(".git/HEAD", head);
    for text in ["1".repeat(40), "nonsense\n".into(), String::new()] {
        w.write(".git/refs/heads/main", &text);
        refused(
            "a damaged branch",
            &w,
            "HEAD does not name a readable commit",
        );
    }
    w.git(&["symbolic-ref", "HEAD", "refs/heads/new"]);
    refused("a branch without a commit", &w, "no commit yet");
    // Without an answer nobody knows which programs have to be switched off.
    for answer in ["exit 0", "exit 3"] {
        let mut w = Work::new(|_| {});
        stand_in(&mut w, "--get-regexp", answer);
        refused(
            "no answer about the filters",
            &w,
            "cannot read the Git configuration",
        );
    }
}

#[path = "empty.rs"]
mod empty;
#[path = "kept.rs"]
mod kept;

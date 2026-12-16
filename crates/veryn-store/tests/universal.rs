//! Filesystem tests for universal project capture.
#![cfg(unix)]

#[path = "universal/routes.rs"]
mod routes;
#[path = "universal/support.rs"]
mod support;

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::symlink;
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use veryn_core::id::{ContentDigest, RepoPath};
use veryn_core::snapshot::project::{
    InvalidPathReason, NonSourceKind, ProjectSkipReason, UnreadReason, captured_suffix,
};
use veryn_core::snapshot::{
    CapturedPath, ProjectEntry, ProjectSnapshot, ReadErrorKind, Route, SourceRoute,
    UnsupportedLanguage,
};
use veryn_store::capture::{
    self, CaptureError, DEFAULT_MAX_FILE_BYTES, PolicyError, ProjectOptions,
};

use routes::{GRAMMARS, grammar, options};
use support::{ModeGuard, SplitMix64, fresh_dir, write};

fn repo_path(text: &str) -> RepoPath {
    RepoPath::new(text).unwrap()
}

fn key(bytes: &[u8]) -> CapturedPath {
    CapturedPath::from_bytes(bytes)
}

fn default_policy() -> RepoPath {
    repo_path("policy.toml")
}

fn capture(root: &Path) -> ProjectSnapshot {
    capture::project(root, &default_policy(), &options()).unwrap()
}

fn unknown(suffix: Option<&str>) -> Route {
    Route::Unknown {
        suffix: suffix.map(str::to_owned),
    }
}

fn not_opened(route: Route) -> ProjectEntry {
    ProjectEntry::NotOpened(route)
}

fn entry<'a>(snapshot: &'a ProjectSnapshot, path: &str) -> &'a ProjectEntry {
    snapshot
        .entries()
        .get(&key(path.as_bytes()))
        .unwrap_or_else(|| panic!("{path} not listed"))
}

/// The captured bytes and grammar of `path`.
fn captured<'a>(snapshot: &'a ProjectSnapshot, path: &str) -> (&'a [u8], &'a str) {
    let file = entry(snapshot, path)
        .source()
        .unwrap_or_else(|| panic!("{path} not captured"));
    (file.bytes(), file.grammar().as_str())
}

/// Every opened relative path, in order, with the snapshot.
fn traced(
    root: &Path,
    policy: &RepoPath,
    options: &ProjectOptions,
) -> (Result<ProjectSnapshot, CaptureError>, Vec<Vec<u8>>) {
    let mut opened = Vec::new();
    let result = capture::project_traced(
        root,
        policy,
        options,
        &mut |names: &mut Vec<OsString>| names.sort(),
        &mut |rel: &[u8]| opened.push(rel.to_vec()),
    );
    (result, opened)
}

/// A mixed project: every grammar suffix, declarations, unsupported, non-source,
/// unknown, hidden and extensionless entries, and excluded directories.
fn mixed_tree(root: &Path) -> Vec<(String, &'static str)> {
    write(root, "policy.toml", "[policy]\n");
    let mut sources = Vec::new();
    for (id, suffixes) in GRAMMARS {
        for suffix in suffixes {
            let rel = format!("{id}/{suffix}/main.{suffix}");
            write(root, &rel, format!("// {id} {suffix}\n"));
            sources.push((rel, id));
        }
    }
    let extra: [(&str, &str); 10] = [
        ("upper/C/a.C", "cpp"),
        ("upper/H/a.H", "cpp"),
        ("upper/PY/a.PY", "python"),
        ("upper/Ts/a.Ts", "typescript"),
        ("compound/a.test.ts", "typescript"),
        ("compound/a.d.tsx", "tsx"),
        ("compound/a.min.js", "javascript"),
        ("compound2/a.D.TSX", "tsx"),
        ("hidden/.py", "python"),
        (".github/scripts/run.py", "python"),
    ];
    for (rel, id) in extra {
        write(root, rel, "x\n");
        sources.push((rel.to_owned(), id));
    }
    for rel in [
        "decl/a.d.ts",
        "decl/b.d.mts",
        "decl/c.d.cts",
        "decl/D.D.TS",
        "db/q.sql",
        "db/R.SQL",
        "db/.sql",
        "ui/a.vue",
        "ui/b.svelte",
        "ui/c.astro",
        "README.md",
        "docs/guide.rst",
        "LICENSE",
        "fx/expected.json",
        "fx/expected.summary",
        "Cargo.toml",
        "web/package.json",
        ".gitignore",
        "src/data.json",
        "fx/policy.toml",
        "notes.weird",
        "objc/a.m",
        "Makefile",
        "bin/tool",
        ".env",
        "trailing.",
        "node_modules/pkg/index.js",
        "src/target/gen.rs",
    ] {
        write(root, rel, "never read\n");
    }
    sources
}

#[test]
fn project_routes_once() {
    let root = fresh_dir("routes");
    let sources = mixed_tree(&root);
    let (options, counts) = routes::counting_options();
    let snapshot = capture::project(&root, &default_policy(), &options).unwrap();

    // All 19 grammars route at least one captured file, each to the expected grammar.
    let mut grammars_seen = BTreeSet::new();
    for (rel, id) in &sources {
        let (bytes, grammar_id) = captured(&snapshot, rel);
        assert_eq!(grammar_id, *id, "{rel}");
        assert!(!bytes.is_empty());
        grammars_seen.insert(grammar_id.to_owned());
    }
    assert_eq!(grammars_seen.len(), 19);
    assert_eq!(snapshot.files().count(), sources.len());

    let expected_listed: [(&str, ProjectEntry); 22] = [
        ("decl/a.d.ts", not_opened(Route::Declaration)),
        ("decl/b.d.mts", not_opened(Route::Declaration)),
        ("decl/c.d.cts", not_opened(Route::Declaration)),
        ("decl/D.D.TS", not_opened(Route::Declaration)),
        (
            "db/q.sql",
            not_opened(Route::UnsupportedLanguage(UnsupportedLanguage::Sql)),
        ),
        (
            "db/R.SQL",
            not_opened(Route::UnsupportedLanguage(UnsupportedLanguage::Sql)),
        ),
        (
            "db/.sql",
            not_opened(Route::UnsupportedLanguage(UnsupportedLanguage::Sql)),
        ),
        (
            "ui/a.vue",
            not_opened(Route::UnsupportedLanguage(UnsupportedLanguage::Vue)),
        ),
        (
            "ui/b.svelte",
            not_opened(Route::UnsupportedLanguage(UnsupportedLanguage::Svelte)),
        ),
        (
            "ui/c.astro",
            not_opened(Route::UnsupportedLanguage(UnsupportedLanguage::Astro)),
        ),
        (
            "README.md",
            not_opened(Route::NonSource(NonSourceKind::Documentation)),
        ),
        (
            "docs/guide.rst",
            not_opened(Route::NonSource(NonSourceKind::Documentation)),
        ),
        (
            "LICENSE",
            not_opened(Route::NonSource(NonSourceKind::Documentation)),
        ),
        (
            "fx/expected.json",
            not_opened(Route::NonSource(NonSourceKind::Oracle)),
        ),
        (
            "fx/expected.summary",
            not_opened(Route::NonSource(NonSourceKind::Oracle)),
        ),
        (
            "Cargo.toml",
            not_opened(Route::NonSource(NonSourceKind::Metadata)),
        ),
        (
            "web/package.json",
            not_opened(Route::NonSource(NonSourceKind::Metadata)),
        ),
        (
            ".gitignore",
            not_opened(Route::NonSource(NonSourceKind::Metadata)),
        ),
        ("src/data.json", not_opened(unknown(Some("json")))),
        ("fx/policy.toml", not_opened(unknown(Some("toml")))),
        ("notes.weird", not_opened(unknown(Some("weird")))),
        ("objc/a.m", not_opened(unknown(Some("m")))),
    ];
    for (rel, expected) in &expected_listed {
        assert_eq!(entry(&snapshot, rel), expected, "{rel}");
    }
    for (rel, suffix) in [
        ("Makefile", None),
        ("bin/tool", None),
        (".env", Some("env")),
        ("trailing.", Some("")),
    ] {
        assert_eq!(entry(&snapshot, rel), &not_opened(unknown(suffix)), "{rel}");
        assert_eq!(captured_suffix(&key(rel.as_bytes())), suffix, "{rel}");
    }

    // Every listed path was classified exactly once; the policy and excluded subtrees
    // never were.
    let counts = counts.lock().unwrap();
    let listed: BTreeMap<String, usize> = snapshot
        .entries()
        .keys()
        .map(|path| (path.as_str().to_owned(), 1))
        .collect();
    assert_eq!(*counts, listed);
    assert!(!counts.contains_key("policy.toml"));
    assert_eq!(
        snapshot.entries().len(),
        sources.len() + expected_listed.len() + 4
    );
    assert_eq!(
        snapshot.excluded_dirs(),
        &BTreeSet::from([key(b"node_modules"), key(b"src/target")])
    );

    // Each path is in exactly one view.
    let views =
        snapshot.files().count() + snapshot.skipped().count() + snapshot.non_source().count();
    assert_eq!(views, snapshot.entries().len());
    let non_source: Vec<&str> = snapshot.non_source().map(|(p, _)| p.as_str()).collect();
    assert_eq!(
        non_source,
        [
            ".gitignore",
            "Cargo.toml",
            "LICENSE",
            "README.md",
            "docs/guide.rst",
            "fx/expected.json",
            "fx/expected.summary",
            "web/package.json",
        ]
    );
}

#[test]
fn project_routes_once_without_a_classifier_claim() {
    let root = fresh_dir("routes-silent");
    mixed_tree(&root);
    let (silent, calls) = routes::silent_options();
    let snapshot = capture::project(&root, &default_policy(), &silent).unwrap();
    assert_eq!(snapshot.files().count(), 0);
    assert_eq!(calls.load(Ordering::SeqCst), snapshot.entries().len());
    assert_eq!(
        entry(&snapshot, "python/py/main.py"),
        &not_opened(unknown(Some("py")))
    );
    assert_eq!(
        entry(&snapshot, "decl/a.d.ts"),
        &not_opened(unknown(Some("ts")))
    );
    // Without grammar routes nothing but the policy is opened.
    let (result, opened) = traced(&root, &default_policy(), &silent);
    assert_eq!(result.unwrap(), snapshot);
    assert_eq!(opened, [b"policy.toml".to_vec()]);
}

#[test]
fn project_policy_presence() {
    // Absent default policy: no policy, everything else captured.
    let root = fresh_dir("policy-absent");
    write(&root, "a.py", "x");
    let absent = capture(&root);
    assert_eq!(absent.policy(), None);
    assert_eq!(captured(&absent, "a.py"), (&b"x"[..], "python"));

    // Present but empty, or malformed text: captured as is and not listed.
    write(&root, "policy.toml", "");
    let empty = capture(&root);
    assert_eq!(empty.policy().unwrap().text().as_ref(), "");
    assert!(!empty.entries().contains_key(&key(b"policy.toml")));
    write(&root, "policy.toml", "[[[ not toml");
    let malformed = capture(&root);
    assert_eq!(malformed.policy().unwrap().text().as_ref(), "[[[ not toml");
    let digests: BTreeSet<ContentDigest> = [&absent, &empty, &malformed]
        .iter()
        .map(|s| *s.digest())
        .collect();
    assert_eq!(digests.len(), 3);

    // A missing explicit non-default path is an error, even beside a root policy.
    let cfg = repo_path("cfg/policy.toml");
    assert_eq!(
        capture::project(&root, &cfg, &options()),
        Err(CaptureError::Policy(PolicyError::Missing))
    );
    write(&root, "cfg/policy.toml", "explicit");
    let explicit = capture::project(&root, &cfg, &options()).unwrap();
    assert_eq!(explicit.policy().unwrap().text().as_ref(), "explicit");
    assert!(!explicit.entries().contains_key(&key(b"cfg/policy.toml")));
    assert_eq!(
        entry(&explicit, "policy.toml"),
        &not_opened(unknown(Some("toml")))
    );

    // Symlinked, dangling, non-regular, invalid, oversized or unreadable: errors.
    type Setup = Box<dyn Fn(&Path)>;
    let cases: Vec<(&str, Setup, CaptureError)> = vec![
        (
            "link",
            Box::new(|r: &Path| {
                write(r, "real.toml", "x");
                symlink(r.join("real.toml"), r.join("policy.toml")).unwrap();
            }),
            CaptureError::Policy(PolicyError::Symlink {
                at: key(b"policy.toml"),
            }),
        ),
        (
            "dangling",
            Box::new(|r: &Path| symlink(r.join("missing.toml"), r.join("policy.toml")).unwrap()),
            CaptureError::Policy(PolicyError::Symlink {
                at: key(b"policy.toml"),
            }),
        ),
        (
            "dir",
            Box::new(|r: &Path| fs::create_dir(r.join("policy.toml")).unwrap()),
            CaptureError::Policy(PolicyError::NotRegularFile),
        ),
        (
            "bytes",
            Box::new(|r: &Path| write(r, "policy.toml", [0xff, 0xfe])),
            CaptureError::Policy(PolicyError::NonUtf8),
        ),
        (
            "large",
            Box::new(|r: &Path| write(r, "policy.toml", "12345")),
            CaptureError::Policy(PolicyError::TooLarge),
        ),
    ];
    let small = ProjectOptions {
        max_file_bytes: 4,
        ..options()
    };
    for (label, setup, error) in cases {
        let dir = fresh_dir(&format!("policy-{label}"));
        write(&dir, "a.py", "x");
        setup(&dir);
        assert_eq!(
            capture::project(&dir, &default_policy(), &small),
            Err(error),
            "{label}"
        );
    }
    let exact = fresh_dir("policy-cap");
    write(&exact, "policy.toml", "1234");
    let at_cap = capture::project(&exact, &default_policy(), &small).unwrap();
    assert_eq!(at_cap.policy().unwrap().len(), 4);

    let socket = fresh_dir("policy-sock");
    let _listener = UnixListener::bind(socket.join("policy.toml")).unwrap();
    assert_eq!(
        capture::project(&socket, &default_policy(), &options()),
        Err(CaptureError::Policy(PolicyError::NotRegularFile))
    );

    let locked = fresh_dir("policy-locked");
    write(&locked, "policy.toml", "x");
    let _guard = ModeGuard::set(locked.join("policy.toml"), 0o000);
    assert_eq!(
        capture::project(&locked, &default_policy(), &options()),
        Err(CaptureError::Policy(PolicyError::Read(
            std::io::ErrorKind::PermissionDenied
        )))
    );
}

/// The policy is found by exact path. On a case-insensitive filesystem a differently
/// cased file is the same file and is not listed again; on a case-sensitive one it is
/// absent and the other file is an ordinary entry.
#[test]
fn project_policy_presence_by_case() {
    let root = fresh_dir("policy-case");
    write(&root, "POLICY.toml", "cased");
    let (result, opened) = traced(&root, &default_policy(), &options());
    let snapshot = result.unwrap();
    if root.join("policy.toml").exists() {
        assert_eq!(snapshot.policy().unwrap().text().as_ref(), "cased");
        assert!(snapshot.entries().is_empty(), "{snapshot:?}");
        assert_eq!(opened, [b"policy.toml".to_vec()]);
    } else {
        assert_eq!(snapshot.policy(), None);
        assert_eq!(
            entry(&snapshot, "POLICY.toml"),
            &not_opened(unknown(Some("toml")))
        );
        assert!(opened.is_empty());
    }
}

/// A policy path that the filesystem resolves to a differently spelled directory entry
/// (Unicode normalization, non-ASCII case, or an equivalent parent directory spelling)
/// is the same entry: it is read once, as the policy, and never listed. Separately
/// named hard links to the policy file, and distinct look-alike files, stay ordinary
/// entries and are read once each. Where the filesystem has no such equivalence the
/// requested spelling does not exist and the explicit policy is missing.
#[test]
fn project_policy_spelling_once() {
    let cases = [
        ("café.py", "cafe\u{301}.py"),
        ("cafe\u{301}.py", "café.py"),
        ("CAFÉ.py", "café.py"),
        ("dír/one.py", "di\u{301}r/one.py"),
        ("DÍR/one.py", "dír/one.py"),
        ("café.toml", "cafe\u{301}.toml"),
        ("café.py", "café.py"),
        ("é.py", "e\u{301}.py"),
        ("É.py", "é.py"),
        ("Dír/x.py", "Di\u{301}r/x.py"),
        ("π.toml", "Π.toml"),
        ("ﬁle.toml", "ﬁle.toml"),
    ];
    let mut equivalent = 0;
    for (index, (disk, requested)) in cases.into_iter().enumerate() {
        let root = fresh_dir(&format!("policy-spelling-{index}"));
        write(&root, disk, "policy");
        let dir = disk.rsplit_once('/').map_or("", |(dir, _)| dir);
        let sibling = if dir.is_empty() {
            "hard.py".to_owned()
        } else {
            format!("{dir}/hard.py")
        };
        fs::hard_link(root.join(disk), root.join(&sibling)).unwrap();
        fs::create_dir(root.join("other")).unwrap();
        fs::hard_link(root.join(disk), root.join("other/hard.py")).unwrap();
        fs::hard_link(root.join(disk), root.join("keep.py")).unwrap();
        write(&root, "cafe.py", "distinct");
        // Look the hard links up last, so a resolver that reports the most recently
        // used link name would name a hard link instead of the policy entry.
        fs::metadata(root.join(&sibling)).unwrap();
        fs::metadata(root.join("other/hard.py")).unwrap();
        fs::metadata(root.join("keep.py")).unwrap();

        let policy = repo_path(requested);
        let (result, opened) = traced(&root, &policy, &options());
        if !root.join(requested).exists() {
            assert!(
                matches!(result, Err(CaptureError::Policy(PolicyError::Missing))),
                "{disk:?} as {requested:?}: {result:?}"
            );
            continue;
        }
        if disk != requested {
            equivalent += 1;
        }
        let snapshot = result.unwrap();
        assert_eq!(
            snapshot.policy().unwrap().text().as_ref(),
            "policy",
            "{disk:?} as {requested:?}"
        );
        let expected: BTreeMap<CapturedPath, ProjectEntry> = [
            (sibling.as_str(), "policy"),
            ("other/hard.py", "policy"),
            ("keep.py", "policy"),
            ("cafe.py", "distinct"),
        ]
        .into_iter()
        .map(|(path, contents)| {
            let file =
                veryn_core::snapshot::SourceFile::new(grammar("python"), contents.as_bytes());
            (key(path.as_bytes()), ProjectEntry::Captured(file))
        })
        .collect();
        assert_eq!(snapshot.entries(), &expected, "{disk:?} as {requested:?}");
        let mut walked = opened[1..].to_vec();
        walked.sort();
        let mut want = vec![
            sibling.as_bytes().to_vec(),
            b"other/hard.py".to_vec(),
            b"keep.py".to_vec(),
            b"cafe.py".to_vec(),
        ];
        want.sort();
        assert_eq!(opened[0], requested.as_bytes(), "{disk:?} as {requested:?}");
        assert_eq!(walked, want, "{disk:?} as {requested:?}");
    }
    eprintln!("equivalent spellings exercised: {equivalent}");
}

/// Entries that must not be read sit at mode 000, so opening one would show up as a
/// read error. The trace shows exactly which files the walk opens.
#[test]
fn project_never_opens_skips() {
    let root = fresh_dir("unread");
    let sources = mixed_tree(&root);
    let never: Vec<&str> = [
        "decl/a.d.ts",
        "db/q.sql",
        "ui/a.vue",
        "README.md",
        "fx/expected.json",
        "Cargo.toml",
        "src/data.json",
        "fx/policy.toml",
        "notes.weird",
        "Makefile",
        ".env",
        "node_modules/pkg/index.js",
        "src/target/gen.rs",
    ]
    .to_vec();
    write(&root, "locked/l.go", "package l\n");
    write(&root, "outside/secret.py", "secret\n");
    symlink(root.join("outside/secret.py"), root.join("link.py")).unwrap();
    symlink(root.join("outside"), root.join("linkdir")).unwrap();
    symlink(root.join("missing.go"), root.join("dangling.go")).unwrap();
    let _sock_py = UnixListener::bind(root.join("s.py")).unwrap();
    let _sock_other = UnixListener::bind(root.join("s.weird")).unwrap();
    let mut guards: Vec<ModeGuard> = never
        .iter()
        .map(|rel| ModeGuard::set(root.join(rel), 0o000))
        .collect();
    guards.push(ModeGuard::set(root.join("locked/l.go"), 0o000));

    let (result, opened) = traced(&root, &default_policy(), &options());
    let snapshot = result.unwrap();
    drop(guards);

    for rel in &never {
        if let Some(found) = snapshot.entries().get(&key(rel.as_bytes())) {
            assert!(
                matches!(found, ProjectEntry::NotOpened(_)),
                "{rel}: {found:?}"
            );
        }
    }
    assert_eq!(
        entry(&snapshot, "locked/l.go"),
        &ProjectEntry::Unread {
            grammar: grammar("go"),
            reason: UnreadReason::ReadError(ReadErrorKind::PermissionDenied),
        }
    );
    assert_eq!(
        entry(&snapshot, "link.py"),
        &ProjectEntry::Symlink(Route::Grammar(grammar("python")))
    );
    assert_eq!(
        entry(&snapshot, "linkdir"),
        &ProjectEntry::Symlink(unknown(None))
    );
    assert_eq!(
        entry(&snapshot, "dangling.go"),
        &ProjectEntry::Symlink(Route::Grammar(grammar("go")))
    );
    assert_eq!(
        entry(&snapshot, "s.py"),
        &ProjectEntry::Unread {
            grammar: grammar("python"),
            reason: UnreadReason::ReadError(ReadErrorKind::NotRegularFile),
        }
    );
    assert_eq!(
        entry(&snapshot, "s.weird"),
        &not_opened(unknown(Some("weird")))
    );
    assert_eq!(
        captured(&snapshot, "outside/secret.py"),
        (&b"secret\n"[..], "python")
    );

    // Opened: the policy once, then each grammar-route regular file once. Nothing
    // else, and the locked grammar file is the only failed open.
    let mut expected: Vec<Vec<u8>> = sources
        .iter()
        .map(|(rel, _)| rel.as_bytes().to_vec())
        .collect();
    expected.push(b"locked/l.go".to_vec());
    expected.push(b"outside/secret.py".to_vec());
    expected.sort();
    assert_eq!(opened[0], b"policy.toml");
    let mut walk_opens = opened[1..].to_vec();
    walk_opens.sort();
    let unique: BTreeSet<&Vec<u8>> = walk_opens.iter().collect();
    assert_eq!(unique.len(), walk_opens.len(), "a file was opened twice");
    assert_eq!(walk_opens, expected);
}

#[test]
fn project_digest_order() {
    let root = fresh_dir("order");
    mixed_tree(&root);
    let baseline = capture(&root);
    for seed in 0..8_u64 {
        let mut rng = SplitMix64(seed);
        let shuffled = capture::project_traced(
            &root,
            &default_policy(),
            &options(),
            &mut |names: &mut Vec<OsString>| rng.shuffle(names),
            &mut |_: &[u8]| {},
        )
        .unwrap();
        assert_eq!(shuffled, baseline, "seed {seed}");
    }
    let reversed = capture::project_traced(
        &root,
        &default_policy(),
        &options(),
        &mut |names: &mut Vec<OsString>| {
            names.sort();
            names.reverse();
        },
        &mut |_: &[u8]| {},
    )
    .unwrap();
    assert_eq!(reversed, baseline);

    // The same tree elsewhere, or reached through a symlinked root, has the same digest.
    let copy = fresh_dir("order-copy");
    mixed_tree(&copy);
    assert_eq!(capture(&copy).digest(), baseline.digest());
    let parent = fresh_dir("order-link");
    symlink(&root, parent.join("root")).unwrap();
    assert_eq!(capture(&parent.join("root")).digest(), baseline.digest());

    // Stable under edits the snapshot never reads.
    for rel in [
        "node_modules/pkg/index.js",
        "node_modules/pkg/new.py",
        "src/target/gen.rs",
        "README.md",
        "fx/expected.json",
        "src/data.json",
        "notes.weird",
        "decl/a.d.ts",
        "db/q.sql",
    ] {
        write(&root, rel, "edited, never read\n");
    }
    assert_eq!(capture(&root), baseline);

    // Sensitive to routes, policy text, policy presence and source bytes.
    let rerouted = ProjectOptions::new(Arc::new(|path: &RepoPath| {
        if path.as_str().ends_with(".rb") {
            Some(SourceRoute::Grammar(grammar("python")))
        } else {
            routes::classify(path)
        }
    }));
    let changed = [
        (
            "route",
            *capture::project(&root, &default_policy(), &rerouted)
                .unwrap()
                .digest(),
        ),
        ("policy", {
            let dir = fresh_dir("order-policy");
            mixed_tree(&dir);
            write(&dir, "policy.toml", "[policy] # edited\n");
            *capture(&dir).digest()
        }),
        ("no policy", {
            let dir = fresh_dir("order-nopolicy");
            mixed_tree(&dir);
            fs::rename(dir.join("policy.toml"), dir.join("fx/moved")).unwrap();
            *capture(&dir).digest()
        }),
        ("bytes", {
            let dir = fresh_dir("order-bytes");
            mixed_tree(&dir);
            write(&dir, "go/go/main.go", "// go go!\n");
            *capture(&dir).digest()
        }),
        ("unknown added", {
            let dir = fresh_dir("order-added");
            mixed_tree(&dir);
            write(&dir, "new.unknown", "");
            *capture(&dir).digest()
        }),
    ];
    let mut digests = BTreeSet::from([*baseline.digest()]);
    for (label, digest) in changed {
        assert!(digests.insert(digest), "{label} did not change the digest");
    }
}

#[test]
fn project_bytes_and_limits() {
    let root = fresh_dir("bytes");
    write(&root, "bad.py", [0xff, 0xfe, b'a']);
    write(&root, "bom.go", "\u{feff}package main\r\n");
    write(&root, "empty.rs", "");
    write(&root, "four.lua", "abcd");
    write(&root, "five.lua", "abcde");
    write(&root, "five.weird", "abcde");
    let small = ProjectOptions {
        max_file_bytes: 4,
        ..options()
    };
    let snapshot = capture::project(&root, &default_policy(), &small).unwrap();
    assert_eq!(captured(&snapshot, "four.lua"), (&b"abcd"[..], "lua"));
    assert_eq!(
        entry(&snapshot, "five.lua"),
        &ProjectEntry::Unread {
            grammar: grammar("lua"),
            reason: UnreadReason::TooLarge,
        }
    );
    assert_eq!(
        entry(&snapshot, "five.weird"),
        &not_opened(unknown(Some("weird")))
    );
    assert_eq!(captured(&snapshot, "empty.rs"), (&b""[..], "rust"));
    assert_eq!(
        entry(&snapshot, "bom.go"),
        &ProjectEntry::Unread {
            grammar: grammar("go"),
            reason: UnreadReason::TooLarge,
        }
    );

    let full = capture(&root);
    // Raw bytes, including invalid UTF-8, a BOM and CRLF, are kept exactly.
    let bad = entry(&full, "bad.py").source().unwrap();
    assert_eq!(&**bad.bytes(), [0xff, 0xfe, b'a']);
    assert_eq!(bad.text(), None);
    assert_eq!(*bad.digest(), ContentDigest::of_bytes(&[0xff, 0xfe, b'a']));
    let bom = entry(&full, "bom.go").source().unwrap();
    assert_eq!(bom.text(), Some("\u{feff}package main\r\n"));

    // The default cap is inclusive.
    let big = fresh_dir("bytes-cap");
    fs::File::create(big.join("exact.c"))
        .unwrap()
        .set_len(DEFAULT_MAX_FILE_BYTES)
        .unwrap();
    fs::File::create(big.join("over.c"))
        .unwrap()
        .set_len(DEFAULT_MAX_FILE_BYTES + 1)
        .unwrap();
    let capped = capture(&big);
    assert_eq!(
        entry(&capped, "exact.c").source().unwrap().len(),
        DEFAULT_MAX_FILE_BYTES
    );
    assert_eq!(
        entry(&capped, "over.c"),
        &ProjectEntry::Unread {
            grammar: grammar("c"),
            reason: UnreadReason::TooLarge,
        }
    );

    // The snapshot keeps its bytes after the source changes or moves away.
    write(&root, "four.lua", "zzzz");
    fs::rename(root.join("bad.py"), big.join("moved.py")).unwrap();
    assert_eq!(captured(&full, "four.lua"), (&b"abcd"[..], "lua"));
    assert_eq!(
        &**entry(&full, "bad.py").source().unwrap().bytes(),
        [0xff, 0xfe, b'a']
    );
    let after = capture(&root);
    assert_ne!(after.digest(), full.digest());
    assert_eq!(captured(&after, "four.lua"), (&b"zzzz"[..], "lua"));
}

#[test]
fn project_paths_and_exclusions() {
    let root = fresh_dir("paths");
    write(&root, "a\\b.py", "x");
    write(&root, "dir\\x/inner.go", "x");
    write(&root, "dir\\x/node_modules/m.go", "x");
    write(&root, "deep/node_modules/m.go", "x");
    write(&root, "deep/a/b/c/d/e.kt", "x");
    write(&root, "venv/lib.py", "x");
    write(&root, ".venv/lib.py", "x");
    write(&root, "__pycache__/x.py", "x");
    write(&root, ".git/config", "x");
    write(&root, "target/out.rs", "x");
    write(&root, "targets/kept.rs", "x");
    write(&root, "node_modules2/kept.rs", "x");
    write(&root, "d\u{e9}j\u{e0}/\u{4e2d}.rb", "x");
    let (options, counts) = routes::counting_options();
    let snapshot = capture::project(&root, &default_policy(), &options).unwrap();

    assert_eq!(
        entry(&snapshot, "a\\b.py"),
        &ProjectEntry::InvalidPath(InvalidPathReason::UnportablePath)
    );
    assert_eq!(
        entry(&snapshot, "dir\\x/inner.go"),
        &ProjectEntry::InvalidPath(InvalidPathReason::UnportablePath)
    );
    let skipped: BTreeMap<&str, ProjectSkipReason> =
        snapshot.skipped().map(|(p, r)| (p.as_str(), r)).collect();
    assert_eq!(
        skipped.get("a\\\\b.py"),
        Some(&ProjectSkipReason::UnportablePath)
    );
    assert_eq!(captured_suffix(&key(b"a\\b.py")), Some("py"));
    for kept in [
        "targets/kept.rs",
        "node_modules2/kept.rs",
        "deep/a/b/c/d/e.kt",
        "d\u{e9}j\u{e0}/\u{4e2d}.rb",
    ] {
        captured(&snapshot, kept);
    }
    assert_eq!(
        snapshot.excluded_dirs(),
        &BTreeSet::from([
            key(b".git"),
            key(b".venv"),
            key(b"__pycache__"),
            key(b"deep/node_modules"),
            key(b"dir\\x/node_modules"),
            key(b"target"),
            key(b"venv"),
        ])
    );
    // Invalid paths never reach the classifier.
    let counts = counts.lock().unwrap();
    assert!(counts.keys().all(|p| !p.contains('\\')), "{counts:?}");
    assert_eq!(counts.len(), snapshot.entries().len() - 2);

    // Non-UTF-8 names, where the filesystem allows them.
    let raw = fresh_dir("paths-raw");
    let name =
        OsString::from(<std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(b"\xff.py"));
    if fs::write(raw.join(&name), "x").is_ok() {
        let snapshot = capture(&raw);
        assert_eq!(
            snapshot.entries().get(&key(b"\xff.py")),
            Some(&ProjectEntry::InvalidPath(InvalidPathReason::NonUtf8Path))
        );
    } else {
        eprintln!("not run: this filesystem rejects non-UTF-8 names");
    }

    // A directory swapped for an outside symlink mid-walk aborts the capture.
    let parent = fresh_dir("paths-swap");
    let inner = parent.join("root");
    write(&inner, "a/trigger.py", "x");
    write(&inner, "b/x.py", "x");
    write(&parent, "outside/evil.py", "x");
    let mut swapped = false;
    let result = capture::project_traced(
        &inner,
        &default_policy(),
        &routes::options(),
        &mut |names: &mut Vec<OsString>| {
            names.sort();
            if names.iter().any(|name| name.to_str() == Some("trigger.py")) {
                fs::rename(inner.join("b"), parent.join("b-aside")).unwrap();
                symlink(parent.join("outside"), inner.join("b")).unwrap();
                swapped = true;
            }
        },
        &mut |_: &[u8]| {},
    );
    assert!(swapped);
    assert_eq!(result, Err(CaptureError::OutsideRoot { path: key(b"b") }));

    // Root problems are errors.
    let missing = parent.join("no-such-root");
    assert_eq!(
        capture::project(&missing, &default_policy(), &routes::options()),
        Err(CaptureError::Root(std::io::ErrorKind::NotFound))
    );
    write(&parent, "file-root", "x");
    assert_eq!(
        capture::project(
            &parent.join("file-root"),
            &default_policy(),
            &routes::options()
        ),
        Err(CaptureError::RootNotDirectory)
    );
    // An empty directory is a valid, empty project.
    let empty = fresh_dir("paths-empty");
    let snapshot = capture(&empty);
    assert!(snapshot.entries().is_empty() && snapshot.policy().is_none());
}

/// The strict capture is unchanged by the project entry point.
#[test]
fn strict_capture_still_ignores_unknown_entries() {
    let root = fresh_dir("strict");
    write(&root, "policy.toml", "abc");
    write(&root, "a.ts", "x");
    write(&root, "b.weird", "x");
    let strict = capture::from_dir(
        &root,
        &default_policy(),
        &capture::CaptureOptions::with_analyzed([(
            "ts",
            veryn_core::snapshot::Language::TypeScript,
        )]),
    )
    .unwrap();
    assert_eq!(strict.files().len(), 1);
    assert!(strict.skipped().is_empty());
    let project = capture(&root);
    assert_eq!(project.entries().len(), 2);
    assert_ne!(project.digest(), strict.digest());
}

#[test]
fn project_mixed_read_batches() {
    let root = fresh_dir("mixed-reads");
    let languages = [("go", "go"), ("java", "java"), ("rb", "ruby")];
    let mut expected = Vec::new();
    for i in 0..=256 {
        let (suffix, id) = languages[i % languages.len()];
        let path = format!("{i:03}.{suffix}");
        let mut bytes = format!("file-{i:03}").into_bytes();
        match i {
            0 => bytes.clear(),
            127 | 255 => bytes.push(b'!'),
            128 | 256 => bytes[0] = 0xff,
            _ => {}
        }
        write(&root, &path, &bytes);
        expected.push((path, id, bytes));
    }
    write(&root, "notes.weird", "unknown");
    write(&root, "types.d.ts", "decl");
    write(&root, "node_modules/child.go", "excluded");

    let policy = default_policy();
    let limited = ProjectOptions {
        max_file_bytes: 8,
        ..options()
    };
    let snapshot = capture::project(&root, &policy, &limited).unwrap();
    let (sorted, opened) = traced(&root, &policy, &limited);
    let mut reverse_opens = Vec::new();
    let reversed = capture::project_traced(
        &root,
        &policy,
        &limited,
        &mut |names: &mut Vec<OsString>| {
            names.sort();
            names.reverse();
        },
        &mut |rel: &[u8]| reverse_opens.push(rel.to_vec()),
    )
    .unwrap();

    let mut paths: Vec<_> = expected
        .iter()
        .map(|(path, _, _)| path.as_bytes())
        .collect();
    assert_eq!(opened, paths);
    paths.reverse();
    assert_eq!(reverse_opens, paths);
    for other in [sorted.unwrap(), reversed] {
        assert_eq!(other, snapshot);
        assert_eq!(other.manifest(), snapshot.manifest());
        assert_eq!(other.digest(), snapshot.digest());
    }

    assert_eq!(snapshot.policy(), None);
    assert_eq!(snapshot.entries().len(), 259);
    assert_eq!(snapshot.files().count(), 255);
    for (i, (path, id, bytes)) in expected.iter().enumerate() {
        if matches!(i, 127 | 255) {
            assert_eq!(
                entry(&snapshot, path),
                &ProjectEntry::Unread {
                    grammar: grammar(id),
                    reason: UnreadReason::TooLarge,
                },
                "{path}"
            );
        } else {
            assert_eq!(captured(&snapshot, path), (bytes.as_slice(), *id), "{path}");
        }
    }
    assert_eq!(
        entry(&snapshot, "notes.weird"),
        &not_opened(unknown(Some("weird")))
    );
    assert_eq!(
        entry(&snapshot, "types.d.ts"),
        &not_opened(Route::Declaration)
    );
    assert!(snapshot.excluded_dirs().contains(&key(b"node_modules")));
    assert!(
        !snapshot
            .entries()
            .contains_key(&key(b"node_modules/child.go"))
    );
}

#[path = "resolve/calls.rs"]
mod calls;
#[path = "resolve/classified.rs"]
mod classified;
#[path = "resolve/configured.rs"]
mod configured;
#[path = "resolve/graph.rs"]
mod graph;
#[path = "resolve/require.rs"]
mod require;
#[path = "resolve/require_members.rs"]
mod require_members;
#[path = "resolve/settings.rs"]
mod settings;
#[path = "resolve/worker.rs"]
mod worker;

use veryn_core::{
    id::RepoPath,
    snapshot::{
        CapturedPath, FileEntry, Language, PolicySource, ReadErrorKind, SkipReason, Snapshot,
    },
};
use veryn_lang::resolve::{Failure, Request, Resolution, Resolver};

fn path(name: &str) -> RepoPath {
    RepoPath::new(name).unwrap()
}

fn snapshot(files: &[&str], skipped: &[(&str, SkipReason)], excluded: &[&str]) -> Snapshot {
    let files = files
        .iter()
        .map(|name| {
            let language = match name.rsplit('.').next() {
                Some("py") => Language::Python,
                Some("js" | "mjs" | "cjs" | "jsx") => Language::JavaScript,
                _ => Language::TypeScript,
            };
            (path(name), FileEntry::new("", language))
        })
        .collect();
    Snapshot::new(
        files,
        skipped
            .iter()
            .map(|(p, r)| (CapturedPath::from_bytes(p.as_bytes()), *r))
            .collect(),
        excluded
            .iter()
            .map(|p| CapturedPath::from_bytes(p.as_bytes()))
            .collect(),
        PolicySource::new(path("policy.toml"), ""),
    )
}

fn script(snapshot: &Snapshot, spec: &str) -> Resolution {
    Resolver::new(snapshot).resolve(&path("src/main.ts"), Request::Script(spec))
}

const PROBES: [&str; 12] = [
    "src/auth.ts",
    "src/auth.tsx",
    "src/auth.js",
    "src/auth.mjs",
    "src/auth.cjs",
    "src/auth.jsx",
    "src/auth/index.ts",
    "src/auth/index.tsx",
    "src/auth/index.js",
    "src/auth/index.mjs",
    "src/auth/index.cjs",
    "src/auth/index.jsx",
];

fn paths(names: &[&str]) -> Vec<RepoPath> {
    names.iter().map(|name| path(name)).collect()
}

#[test]
fn each_candidate_wins_over_every_later_subset_and_records_exact_prior_misses() {
    for subset in 0_u16..(1 << PROBES.len()) {
        let mut files = vec!["src/main.ts"];
        for (i, name) in PROBES.iter().enumerate() {
            if subset & (1 << i) != 0 {
                files.push(name);
            }
        }
        let s = snapshot(&files, &[], &[]);
        let result = script(&s, "./auth");
        let first = (subset.trailing_zeros() as usize).min(PROBES.len());
        assert_eq!(
            result.target,
            PROBES.get(first).map(|p| path(p)).ok_or(Failure::Missing)
        );
        assert_eq!(result.missing, paths(&PROBES[..first]));
        assert!(result.packages.is_empty());
    }
}

#[test]
fn fresh_snapshot_add_and_delete_do_not_change_older_results() {
    let base = ["src/main.ts", "src/auth/index.ts"];
    let old = snapshot(&base, &[], &[]);
    let new = snapshot(&[base[0], base[1], "src/auth.ts"], &[], &[]);
    let deleted = snapshot(&base, &[], &[]);
    let old_resolver = Resolver::new(&old);
    let lookup = || old_resolver.resolve(&path(base[0]), Request::Script("./auth"));
    let before = lookup();
    assert_eq!(before.target, Ok(path(base[1])));
    assert_eq!(before.missing, paths(&PROBES[..6]));
    let preferred = script(&new, "./auth");
    assert_eq!(preferred.target, Ok(path("src/auth.ts")));
    assert!(preferred.missing.is_empty());
    assert_eq!(script(&deleted, "./auth"), before);
    assert_eq!(lookup(), before);
}

#[test]
fn skipped_preferred_candidate_is_a_blocker_at_each_position() {
    for reason in [
        SkipReason::TooLarge,
        SkipReason::NonUtf8,
        SkipReason::Symlink,
        SkipReason::ReadError(ReadErrorKind::NotFound),
        SkipReason::ReadError(ReadErrorKind::PermissionDenied),
        SkipReason::UnsupportedLanguage,
    ] {
        for (i, blocked) in PROBES.iter().enumerate() {
            let mut files = vec!["src/main.ts"];
            files.extend_from_slice(&PROBES[i + 1..]);
            let s = snapshot(&files, &[(blocked, reason)], &[]);
            let r = script(&s, "./auth");
            assert_eq!(r.target, Err(Failure::Skipped(path(blocked), reason)));
            assert_eq!(r.missing, paths(&PROBES[..i]));
        }
    }
    let s = snapshot(
        &["src/main.ts", PROBES[0]],
        &[(PROBES[1], SkipReason::TooLarge)],
        &["src/auth"],
    );
    assert_eq!(script(&s, "./auth").target, Ok(path(PROBES[0])));
}

#[test]
fn ancestor_blocks_apply_only_at_component_boundaries() {
    let s = snapshot(
        &[
            "src/main.ts",
            "src/vendor2/x.ts",
            "src/vendor-old/x.ts",
            "src/linked2/x.ts",
        ],
        &[("src/linked", SkipReason::Symlink)],
        &["src/vendor"],
    );
    let hidden = script(&s, "./vendor/sub/x");
    assert_eq!(hidden.target, Err(Failure::Excluded(path("src/vendor"))));
    assert!(hidden.missing.is_empty());
    let link = script(&s, "./linked/x");
    assert_eq!(
        link.target,
        Err(Failure::Skipped(path("src/linked"), SkipReason::Symlink))
    );
    assert!(link.missing.is_empty());
    for name in ["vendor2", "vendor-old", "linked2"] {
        assert_eq!(
            script(&s, &format!("./{name}/x")).target,
            Ok(path(&format!("src/{name}/x.ts")))
        );
    }
    let blocked = script(&s, "./vendor");
    assert_eq!(blocked.target, Err(Failure::Excluded(path("src/vendor"))));
    assert_eq!(blocked.missing.len(), 6);
}

#[test]
fn literal_paths_preserve_case_and_do_not_cross_directory_boundaries() {
    let s = snapshot(
        &[
            "src/main.ts",
            "src/Auth.ts",
            "src/auth.js",
            "src/β.ts",
            "src/sub/auth.ts",
            "src/index.ts",
            "index.ts",
            "auth.ts",
            "other/auth.ts",
            "src/sub/index.js",
        ],
        &[],
        &[],
    );
    for (spec, want) in [
        ("./auth", "src/auth.js"),
        ("./Auth", "src/Auth.ts"),
        ("./β", "src/β.ts"),
        ("./sub/auth", "src/sub/auth.ts"),
        ("./sub/../auth.js", "src/auth.js"),
        ("../auth", "auth.ts"),
        ("../other/./auth", "other/auth.ts"),
        (".", "src/index.ts"),
        ("..", "index.ts"),
        ("./sub/", "src/sub/index.js"),
    ] {
        assert_eq!(script(&s, spec).target, Ok(path(want)), "{spec}");
    }
    assert_eq!(script(&s, "./AUTH").target, Err(Failure::Missing));
    let exact = script(&s, "./auth.ts");
    assert_eq!(exact.target, Err(Failure::Missing));
    assert_eq!(exact.missing, paths(&["src/auth.ts"]));
    let root = Resolver::new(&s);
    assert_eq!(
        root.resolve(&path("auth.ts"), Request::Script("./index"))
            .target,
        Ok(path("index.ts"))
    );
    assert_eq!(
        root.resolve(&path("auth.ts"), Request::Script("../auth"))
            .target,
        Err(Failure::EscapesRoot)
    );
}

#[test]
fn declaration_results_never_win_even_after_extension_expansion() {
    for s in [
        snapshot(
            &[
                "src/main.ts",
                "src/auth.d.ts",
                "src/auth.d.mts",
                "src/auth.d.cts",
            ],
            &[],
            &[],
        ),
        snapshot(
            &["src/main.ts"],
            &[("src/auth.d.ts", SkipReason::DeclarationFile)],
            &[],
        ),
    ] {
        for spec in ["./auth.d.ts", "./auth.d.mts", "./auth.d.cts"] {
            assert_eq!(script(&s, spec).target, Err(Failure::Declaration));
        }
        for spec in ["./auth", "./auth.d"] {
            let r = script(&s, spec);
            assert_eq!(r.target, Err(Failure::Missing));
            assert!(!r.missing.contains(&path("src/auth.d.ts")));
        }
    }
    let s = snapshot(&["src/main.ts", "src/auth.d.ts", "src/auth.d.js"], &[], &[]);
    assert_eq!(script(&s, "./auth.d").target, Ok(path("src/auth.d.js")));
}

#[test]
fn unsupported_or_escaping_requests_never_start_probing() {
    let s = snapshot(&["src/main.ts", "src/auth.ts", "src/auth.py"], &[], &[]);
    let r = Resolver::new(&s);
    for (req, failure) in [
        (Request::Dynamic, Failure::Dynamic),
        (Request::Configured, Failure::Configuration),
        (Request::Script("auth"), Failure::BareSpecifier),
        (Request::Script("@org/auth"), Failure::BareSpecifier),
        (Request::Script("../../outside"), Failure::EscapesRoot),
        (Request::Script("../../src/auth"), Failure::EscapesRoot),
        (
            Request::Script("./sub/../../../src/auth"),
            Failure::EscapesRoot,
        ),
        (
            Request::Python("auth"),
            Failure::WrongLanguage(path("src/main.ts")),
        ),
    ] {
        let res = r.resolve(&path("src/main.ts"), req);
        assert_eq!(res.target, Err(failure));
        assert!(res.missing.is_empty());
    }
    for spec in [
        "",
        "/src/auth",
        "./a//b",
        "./..\\auth",
        "./auth#x",
        "./auth?x",
        "./a\0b",
        "./%2e%2e/auth",
        "C:/auth",
    ] {
        assert_eq!(
            script(&s, spec).target,
            Err(Failure::InvalidSpecifier),
            "{spec:?}"
        );
    }
    assert_eq!(
        r.resolve(&path("missing.ts"), Request::Script("./auth"))
            .target,
        Err(Failure::MissingImporter)
    );
}

fn py(s: &Snapshot, importer: &str, name: &str) -> Resolution {
    Resolver::new(s).resolve(&path(importer), Request::Python(name))
}

const MODULE: &str = "pkg/sub/m.py";
const INIT: &str = "pkg/sub/__init__.py";

#[test]
fn python_import_roots_and_relative_dots_in_modules_and_initializers() {
    let s = snapshot(
        &[
            MODULE,
            INIT,
            "pkg/__init__.py",
            "util.py",
            "pkg/util.py",
            "pkg/sub/util.py",
            "top.py",
        ],
        &[],
        &[],
    );
    for importer in [MODULE, INIT] {
        for (name, target, miss) in [
            ("util", "util.py", "util/__init__.py"),
            (".util", "pkg/sub/util.py", "pkg/sub/util/__init__.py"),
            ("..util", "pkg/util.py", "pkg/util/__init__.py"),
        ] {
            let r = py(&s, importer, name);
            assert_eq!(r.target, Ok(path(target)));
            assert_eq!(r.missing, paths(&[miss]));
        }
        assert_eq!(py(&s, importer, ".").target, Ok(path(INIT)));
        assert_eq!(py(&s, importer, "..").target, Ok(path("pkg/__init__.py")));
        for spec in ["...util", "...", "....util"] {
            assert_eq!(py(&s, importer, spec).target, Err(Failure::EscapesRoot));
        }
    }
    assert_eq!(py(&s, "top.py", ".util").target, Err(Failure::EscapesRoot));
    assert_eq!(
        py(&s, "pkg/__init__.py", "..util").target,
        Err(Failure::EscapesRoot)
    );
    assert_eq!(py(&s, "top.py", "util").target, Ok(path("util.py")));
}

#[test]
fn python_prefers_packages_and_records_intermediate_initializers() {
    let s = snapshot(
        &[
            MODULE,
            INIT,
            "pkg.py",
            "pkg/sub.py",
            "pkg/__init__.py",
            "pkg/sub/_u2.py",
            "top.py",
        ],
        &[],
        &[],
    );
    let sub = py(&s, "top.py", "pkg.sub");
    assert_eq!(sub.target, Ok(path(INIT)));
    assert_eq!(sub.packages, paths(&["pkg/__init__.py"]));
    assert!(sub.missing.is_empty());
    let module = py(&s, "top.py", "pkg.sub.m");
    assert_eq!(module.target, Ok(path(MODULE)));
    assert_eq!(module.packages, paths(&["pkg/__init__.py", INIT]));
    assert_eq!(module.missing, paths(&["pkg/sub/m/__init__.py"]));
    let relative = py(&s, MODULE, "..sub._u2");
    assert_eq!(relative.target, Ok(path("pkg/sub/_u2.py")));
    assert_eq!(relative.packages, paths(&[INIT]));
    assert_eq!(py(&s, "top.py", "Pkg").target, Err(Failure::Missing));
}

#[test]
fn python_never_skips_ambiguous_or_nonpackage_components() {
    let s = snapshot(
        &[
            "top.py",
            "pkg/__init__.py",
            MODULE,
            "util.py",
            "util/name.py",
        ],
        &[],
        &[],
    );
    let namespace = py(&s, "top.py", "pkg.sub.m");
    assert_eq!(
        namespace.target,
        Err(Failure::NamespacePackage(path("pkg/sub")))
    );
    assert_eq!(namespace.missing, paths(&[INIT, "pkg/sub.py"]));
    assert_eq!(namespace.packages, paths(&["pkg/__init__.py"]));
    assert_eq!(
        py(&s, "top.py", "util.name").target,
        Err(Failure::NotPackage(path("util.py")))
    );
    assert_eq!(py(&s, "top.py", "util").target, Ok(path("util.py")));
    let absent = py(&s, "top.py", "missing.child");
    assert_eq!(absent.target, Err(Failure::Missing));
    assert_eq!(
        absent.missing,
        paths(&["missing/__init__.py", "missing.py"])
    );
}

#[test]
fn python_unreadable_package_or_module_blocks_fallback() {
    let reason = SkipReason::ReadError(ReadErrorKind::PermissionDenied);
    let namespace = snapshot(
        &[MODULE, INIT, "util.py", "pkg/sub/u.py"],
        &[("util/__init__.py", reason), ("missing.py", reason)],
        &["pkg/sub/u"],
    );
    assert_eq!(
        py(&namespace, MODULE, ".u"),
        Resolution {
            target: Err(Failure::NamespacePackage(path("pkg"))),
            missing: paths(&["pkg/__init__.py", "pkg.py"]),
            packages: vec![],
        }
    );
    let s = snapshot(
        &[MODULE, INIT, "pkg/__init__.py", "util.py", "pkg/sub/u.py"],
        &[("util/__init__.py", reason), ("missing.py", reason)],
        &["pkg/sub/u"],
    );
    let blocked = py(&s, MODULE, "util");
    assert_eq!(
        blocked.target,
        Err(Failure::Skipped(path("util/__init__.py"), reason))
    );
    assert!(blocked.missing.is_empty());
    assert_eq!(
        py(&s, MODULE, ".u").target,
        Err(Failure::Excluded(path("pkg/sub/u")))
    );
    let no_file = py(&s, MODULE, "missing");
    assert_eq!(
        no_file.target,
        Err(Failure::Skipped(path("missing.py"), reason))
    );
    assert_eq!(no_file.missing, paths(&["missing/__init__.py"]));
}

#[test]
fn python_rejects_invalid_names_without_partial_lookups() {
    let s = snapshot(&[MODULE, INIT, "pkg/__init__.py"], &[], &[]);
    for name in [
        "",
        "pkg.",
        "pkg..util",
        "pkg/child",
        "pkg.9mod",
        "pkg.bad-name",
        "util\0",
        "pkg.\\util",
    ] {
        let r = py(&s, MODULE, name);
        assert_eq!(r.target, Err(Failure::InvalidSpecifier));
        assert!(r.missing.is_empty() && r.packages.is_empty());
    }
}

#[test]
fn explicit_script_suffixes_do_not_fall_through_to_neighbors() {
    for suffix in ["mts", "cts", "ts", "tsx", "js", "mjs", "cjs", "jsx"] {
        let exact = format!("src/unit.{suffix}");
        let spec = format!("./unit.{suffix}");
        let neighbor = format!("{exact}.ts");
        let index = format!("{exact}/index.ts");
        let files = ["src/main.ts", "src/unit.v2.ts", &neighbor, &index];
        let absent = snapshot(&files, &[], &[]);
        assert_eq!(
            script(&absent, &spec),
            Resolution {
                target: Err(Failure::Missing),
                missing: vec![path(&exact)],
                packages: vec![],
            }
        );
        let present = snapshot(
            &["src/main.ts", "src/unit.v2.ts", &neighbor, &exact],
            &[],
            &[],
        );
        let blocked = snapshot(
            &["src/main.ts", "src/unit.v2.ts", &neighbor],
            &[(&exact, SkipReason::TooLarge)],
            &[],
        );
        assert_eq!(
            script(&present, &spec),
            Resolution {
                target: Ok(path(&exact)),
                missing: vec![],
                packages: vec![]
            }
        );
        assert_eq!(
            script(&blocked, &spec),
            Resolution {
                target: Err(Failure::Skipped(path(&exact), SkipReason::TooLarge)),
                missing: vec![],
                packages: vec![]
            }
        );
        for s in [&absent, &present, &blocked] {
            let dotted = script(s, "./unit.v2");
            assert_eq!(dotted.target, Ok(path("src/unit.v2.ts")));
            assert!(dotted.missing.is_empty());
        }
    }
}

#[test]
fn explicit_only_suffixes_never_join_the_implicit_probe_order() {
    for suffix in ["mts", "cts"] {
        let exact = format!("src/auth.{suffix}");
        let index = format!("src/auth/index.{suffix}");
        let declaration = format!("src/auth.d.{suffix}");
        let neighbor = format!("{declaration}.ts");
        let s = snapshot(
            &["src/main.ts", &exact, &index, &declaration, &neighbor],
            &[],
            &[],
        );
        let implicit = script(&s, "./auth");
        assert_eq!(implicit.target, Err(Failure::Missing));
        assert_eq!(implicit.missing, paths(&PROBES));
        let declared = script(&s, &format!("./auth.d.{suffix}"));
        assert_eq!(declared.target, Err(Failure::Declaration));
        assert!(declared.missing.is_empty());
        let fallback = snapshot(
            &["src/main.ts", &exact, &index, "src/auth/index.jsx"],
            &[],
            &[],
        );
        let result = script(&fallback, "./auth");
        assert_eq!(result.target, Ok(path("src/auth/index.jsx")));
        assert_eq!(result.missing, paths(&PROBES[..11]));
    }
}

#[test]
fn regular_anchors_beat_modules_without_adding_target_packages() {
    let s = snapshot(
        &[
            "pkg/m.py",
            "pkg/__init__.py",
            MODULE,
            INIT,
            "pkg.py",
            "pkg/sub.py",
            "pkg/util.py",
            "pkg/sub/util.py",
            "util.py",
        ],
        &[],
        &[],
    );
    for importer in ["pkg/m.py", "pkg/__init__.py", MODULE, INIT] {
        let top = !importer.starts_with("pkg/sub/");
        let (marker, local, miss) = if top {
            ("pkg/__init__.py", "pkg/util.py", "pkg/util/__init__.py")
        } else {
            (INIT, "pkg/sub/util.py", "pkg/sub/util/__init__.py")
        };
        assert_eq!(
            py(&s, importer, ".util"),
            Resolution {
                target: Ok(path(local)),
                missing: paths(&[miss]),
                packages: vec![]
            }
        );
        assert_eq!(
            py(&s, importer, "."),
            Resolution {
                target: Ok(path(marker)),
                missing: vec![],
                packages: vec![]
            }
        );
        if top {
            for spec in ["..", "..util"] {
                assert_eq!(py(&s, importer, spec).target, Err(Failure::EscapesRoot));
            }
        } else {
            assert_eq!(
                py(&s, importer, "..util"),
                Resolution {
                    target: Ok(path("pkg/util.py")),
                    missing: paths(&["pkg/util/__init__.py"]),
                    packages: vec![]
                }
            );
            assert_eq!(
                py(&s, importer, ".."),
                Resolution {
                    target: Ok(path("pkg/__init__.py")),
                    missing: vec![],
                    packages: vec![]
                }
            );
        }
        assert_eq!(
            py(&s, importer, "pkg.sub.util"),
            Resolution {
                target: Ok(path("pkg/sub/util.py")),
                missing: paths(&["pkg/sub/util/__init__.py"]),
                packages: paths(&["pkg/__init__.py", INIT]),
            }
        );
    }
}

#[test]
fn relative_python_checks_the_whole_importer_chain_before_ascending() {
    for (dir, marker, module, regular) in [
        ("pkg", "pkg/__init__.py", "pkg.py", INIT),
        ("pkg/sub", INIT, "pkg/sub.py", "pkg/__init__.py"),
    ] {
        let files = [
            "start.py",
            MODULE,
            regular,
            "pkg/util.py",
            "pkg/sub/util.py",
            "pkg/sub/deep/m.py",
            "pkg/sub/deep/__init__.py",
            "pkg/sub/deep/util.py",
        ];
        let mut with_module = files.to_vec();
        with_module.push(module);
        let reason = SkipReason::TooLarge;
        for (s, target, missing) in [
            (
                snapshot(&files, &[], &[]),
                Failure::NamespacePackage(path(dir)),
                paths(&[marker, module]),
            ),
            (
                snapshot(&with_module, &[], &[]),
                Failure::NotPackage(path(module)),
                paths(&[marker]),
            ),
            (
                snapshot(&files, &[(marker, reason)], &[]),
                Failure::Skipped(path(marker), reason),
                vec![],
            ),
            (
                snapshot(&with_module, &[(marker, reason)], &[]),
                Failure::Skipped(path(marker), reason),
                vec![],
            ),
            (
                snapshot(&files, &[(module, reason)], &[]),
                Failure::Skipped(path(module), reason),
                paths(&[marker]),
            ),
        ] {
            let absolute = py(&s, "start.py", "pkg.sub.util");
            assert_eq!(absolute.target, Err(target.clone()));
            assert_eq!(absolute.missing, missing);
            let prefix = if marker == INIT {
                paths(&["pkg/__init__.py"])
            } else {
                vec![]
            };
            assert_eq!(absolute.packages, prefix);

            let expected = Resolution {
                target: Err(target),
                missing,
                packages: vec![],
            };
            for importer in [MODULE, "pkg/sub/deep/m.py", "pkg/sub/deep/__init__.py"] {
                for spec in [".util", "..util", ".", ".."] {
                    assert_eq!(
                        py(&s, importer, spec),
                        expected,
                        "{marker} {importer} {spec}"
                    );
                }
            }
            if regular == INIT {
                for spec in [".util", "..util", ".", ".."] {
                    assert_eq!(py(&s, INIT, spec), expected);
                }
            } else {
                assert_eq!(py(&s, MODULE, "pkg.util").target, Ok(path("pkg/util.py")));
            }
            // Invalid requests are rejected before probing the package chain.
            for (spec, failure) in [
                ("...util", Failure::EscapesRoot),
                (".invalid..name", Failure::InvalidSpecifier),
            ] {
                assert_eq!(
                    py(&s, MODULE, spec),
                    Resolution {
                        target: Err(failure),
                        missing: vec![],
                        packages: vec![]
                    }
                );
            }
        }
    }
}

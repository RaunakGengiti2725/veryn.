//! Imports of a package of the project by its name: an edge only if the manifests leave
//! one file, else unknown, and never external.

use veryn_core::{
    canon::to_compact_string,
    id::RepoPath,
    snapshot::{CapturedPath, SkipReason},
};
use veryn_lang::graph::{Graph, Reason, Side, Tree, build};

type Files<'a> = &'a [(&'a str, &'a str)];

const OLD: &str = "export function pay() { return 1; }\n";
const NEW: &str = "export function pay() { return 2; }\n";
const ROOT: &str = r#"{"workspaces": ["apps/*", "libs/*"]}"#;
const UI: &str = r#"{"name": "@x/ui", "main": "./index.ts", "types": "index.ts"}"#;
const APP: &str = r#"{"name": "app", "dependencies": {"@x/ui": "workspace:*"}}"#;

fn tree(files: Files<'_>) -> Tree {
    let mut tree = Tree::new();
    for (name, text) in files {
        tree.insert(RepoPath::new(name).unwrap(), text.as_bytes());
    }
    tree
}

/// The graph of a change of one file, with the same other files on both sides.
fn change(name: &str, rest: Files<'_>) -> Graph {
    let side = |text| tree(&[&[(name, text)][..], rest].concat());
    build(&side(OLD), &side(NEW))
}

fn edges(graph: &Graph) -> Vec<String> {
    let edges = graph.edges.iter();
    edges
        .map(|e| format!("{} {} {:?}", e.from, e.to, e.side))
        .collect()
}

/// `edge`, or the reason if the import is unknown. Everything else is a wrong answer.
fn answer(graph: &Graph, importer: &str, target: &str) -> String {
    assert_eq!(graph.counts.imports_external, 0);
    let unknown: Vec<_> = graph.unknown.iter().collect();
    match (graph.edges.as_slice(), unknown.as_slice()) {
        ([edge], []) => {
            assert_eq!((edge.from.as_str(), edge.to.as_str()), (importer, target));
            "edge".to_owned()
        }
        ([], [open]) => {
            assert_eq!(open.path.as_str(), importer);
            format!("{:?}", open.reason)
        }
        _ => panic!("{:?} {:?}", graph.edges.len(), unknown.len()),
    }
}

/// A package `@x/ui` with this manifest and a changed file, imported by `apps/a/b.ts`.
fn ui(manifest: &str, target: &str, spec: &str, more: Files<'_>) -> String {
    let import = format!("import '{spec}';");
    let rest = [
        ("package.json", ROOT),
        ("apps/a/package.json", APP),
        ("libs/ui/package.json", manifest),
        ("apps/a/b.ts", import.as_str()),
    ];
    let target = format!("libs/ui/{target}");
    let graph = change(&target, &[&rest[..], more].concat());
    answer(&graph, "apps/a/b.ts", &target)
}

/// The same with a version of `@x/ui` in the manifest of the importer.
fn version(root: &str, version: &str) -> String {
    let app = format!(r#"{{"dependencies": {{"@x/ui": {version}}}}}"#);
    let graph = change(
        "libs/ui/index.ts",
        &[
            ("package.json", root),
            ("apps/a/package.json", &app),
            ("libs/ui/package.json", UI),
            ("apps/a/b.ts", "import '@x/ui';"),
        ],
    );
    answer(&graph, "apps/a/b.ts", "libs/ui/index.ts")
}

const OPEN: &str = "UnresolvedImport";
const TWO: &str = "AmbiguousImport";

#[test]
fn one_and_two_hops_through_a_package_in_each_script_language() {
    for ext in ["ts", "tsx", "js", "jsx"] {
        let index = format!("libs/ui/index.{ext}");
        let (near, far) = (format!("apps/a/b.{ext}"), format!("apps/a/c.{ext}"));
        let manifest = format!(r#"{{"name": "@x/ui", "main": "./index.{ext}"}}"#);
        let graph = change(
            &index,
            &[
                ("apps/a/package.json", APP),
                ("libs/ui/package.json", &manifest),
                (
                    &near,
                    "import { pay } from '@x/ui';\nexport const b = pay;\n",
                ),
                (&far, "import './b';\n"),
            ],
        );
        assert_eq!(
            edges(&graph),
            [format!("{near} {index} Both"), format!("{far} {near} Both")],
            "{ext}"
        );
        assert_eq!(
            (graph.counts.callers_hop1, graph.counts.callers_hop2),
            (1, 1)
        );
        assert!(graph.unknown.is_empty(), "{ext}");
    }
}

#[test]
fn versions_that_can_only_mean_the_package_of_the_project() {
    for text in [
        "workspace:*",
        "workspace:^",
        "workspace:~",
        "workspace:^1.2.0",
        "workspace:1.0.0-beta.1",
        " workspace:* ",
        "*",
        "file:../../libs/ui",
        "link:../../libs/ui",
        "portal:../../libs/ui/",
    ] {
        assert_eq!(version(ROOT, &format!("{text:?}")), "edge", "{text}");
    }
    for text in [
        "^1.2.0",
        "1",
        "latest",
        "",
        "npm:@x/ui@1",
        "github:x/ui",
        "catalog:",
        "workspace:",
        "workspace:other@*",
        "workspace:@x/ui@*",
        "workspace:./libs/ui",
        "workspace:../../libs/ui",
        "file:../../libs",
        "file:../../libs/ui/index.ts",
        "file:../ui",
        "file:/libs/ui",
        "file:~/libs/ui",
        "file:",
        "../../libs/ui",
    ] {
        assert_eq!(version(ROOT, &format!("{text:?}")), OPEN, "{text}");
    }
    assert_eq!(version(ROOT, "1"), OPEN);
}

#[test]
fn a_star_needs_a_workspace_that_lists_the_package() {
    for list in [
        r#"["libs/*"]"#,
        r#"["libs/ui"]"#,
        r#"["./libs/ui/"]"#,
        r#"{"packages": ["apps/*", "libs/*"]}"#,
    ] {
        let root = format!(r#"{{"workspaces": {list}}}"#);
        assert_eq!(version(&root, r#""*""#), "edge", "{list}");
    }
    for root in [
        "{}",
        r#"{"workspaces": []}"#,
        r#"{"workspaces": ["apps/*"]}"#,
        r#"{"workspaces": ["libs"]}"#,
        r#"{"workspaces": ["libs/ui/*"]}"#,
        r#"{"workspaces": ["libs/**"]}"#,
        r#"{"workspaces": ["*/ui"]}"#,
        r#"{"workspaces": ["libs/*", "!libs/ui"]}"#,
        r#"{"workspaces": ["libs/{ui,b}"]}"#,
        r#"{"workspaces": ["libs/*", 1]}"#,
        r#"{"workspaces": "libs/*"}"#,
        r#"{"workspaces": {"nohoist": ["libs/*"]}}"#,
        r#"{"workspaces": ["libs/*"], "#,
    ] {
        assert_eq!(version(root, r#""*""#), OPEN, "{root}");
    }
}

#[test]
fn the_nearest_declaration_decides() {
    let run = |root: &str, app: &str| {
        let graph = change(
            "libs/ui/index.ts",
            &[
                ("package.json", root),
                ("apps/a/package.json", app),
                ("libs/ui/package.json", UI),
                ("apps/a/src/b.ts", "import '@x/ui';"),
            ],
        );
        answer(&graph, "apps/a/src/b.ts", "libs/ui/index.ts")
    };
    let linked = r#"{"devDependencies": {"@x/ui": "workspace:*"}}"#;
    let range = r#"{"dependencies": {"@x/ui": "^1"}}"#;
    assert_eq!(run(linked, "{}"), "edge");
    assert_eq!(run(range, linked), "edge");
    assert_eq!(run(linked, range), OPEN);
    assert_eq!(run("{}", "{}"), OPEN);
    // What a broken manifest declares is not known.
    assert_eq!(run(linked, "{"), OPEN);
    for (other, want) in [("workspace:*", "edge"), ("workspace:^", OPEN), ("^1", OPEN)] {
        for list in [
            "devDependencies",
            "peerDependencies",
            "optionalDependencies",
        ] {
            let app = format!(
                r#"{{"dependencies": {{"@x/ui": "workspace:*"}}, "{list}": {{"@x/ui": "{other}"}}}}"#
            );
            assert_eq!(run("{}", &app), want, "{list} {other}");
        }
    }
}

#[test]
fn a_skipped_manifest_is_not_passed_over() {
    let run = |skip: Option<&str>| {
        let side = |text| {
            let mut tree = tree(&[
                (
                    "package.json",
                    r#"{"dependencies": {"@x/ui": "workspace:*"}}"#,
                ),
                ("libs/ui/package.json", UI),
                ("apps/a/b.ts", "import '@x/ui';"),
                ("libs/ui/index.ts", text),
            ]);
            if let Some(name) = skip {
                let path = CapturedPath::from_bytes(name.as_bytes());
                tree.skip(path, SkipReason::Symlink, None);
            }
            tree
        };
        let graph = build(&side(OLD), &side(NEW));
        (graph.edges.len(), graph.counts.imports_external)
    };
    assert_eq!(run(None), (1, 0));
    assert_eq!(run(Some("apps/package.json")), (0, 0));
    assert_eq!(run(Some("libs/package.json")), (1, 0));
}

#[test]
fn two_packages_of_one_name_settle_nothing() {
    for second in ["libs/a/package.json", "libs/z/package.json"] {
        assert_eq!(
            ui(UI, "index.ts", "@x/ui", &[(second, UI)]),
            OPEN,
            "{second}"
        );
    }
    let other = [("libs/z/package.json", r#"{"name": "@x/uis"}"#)];
    assert_eq!(ui(UI, "index.ts", "@x/ui", &other), "edge");
    // An installed copy is not a package of the project.
    let copy = [("node_modules/@x/ui/package.json", UI)];
    assert_eq!(ui(UI, "index.ts", "@x/ui", &copy), "edge");
}

#[test]
fn an_override_can_lead_elsewhere() {
    for (root, want) in [
        (r#"{"overrides": {"left-pad": "1"}}"#, "edge"),
        (r#"{"overrides": {"@x/ui": "npm:other@1"}}"#, OPEN),
        (r#"{"overrides": {"app": {"@x/ui": "1"}}}"#, OPEN),
        (r#"{"resolutions": {"**/@x/ui": "1"}}"#, OPEN),
        (r#"{"pnpm": {"overrides": {"app>@x/ui": "1"}}}"#, OPEN),
    ] {
        assert_eq!(version(root, r#""workspace:*""#), want, "{root}");
    }
}

#[test]
fn a_package_does_not_import_itself_by_name() {
    let own = r#"{"name": "@x/ui", "dependencies": {"@x/ui": "workspace:*"}}"#;
    let graph = change(
        "libs/ui/index.ts",
        &[
            (
                "package.json",
                r#"{"dependencies": {"@x/ui": "workspace:*"}}"#,
            ),
            ("libs/ui/package.json", own),
            ("libs/ui/b.ts", "import '@x/ui';"),
        ],
    );
    assert_eq!(answer(&graph, "libs/ui/b.ts", "libs/ui/index.ts"), OPEN);
    // A folder whose name only starts the same is another place.
    let graph = change(
        "libs/ui/index.ts",
        &[
            (
                "package.json",
                r#"{"dependencies": {"@x/ui": "workspace:*"}}"#,
            ),
            ("libs/ui/package.json", own),
            ("libs/ui-b/b.ts", "import '@x/ui';"),
        ],
    );
    assert_eq!(answer(&graph, "libs/ui-b/b.ts", "libs/ui/index.ts"), "edge");
}

#[test]
fn exports_that_leave_one_file() {
    for (exports, target, spec) in [
        (r#""./src/a.ts""#, "src/a.ts", "@x/ui"),
        (r#"{".": "./src/a.ts"}"#, "src/a.ts", "@x/ui"),
        (
            r#"{"import": "./a.ts", "default": "./a.ts"}"#,
            "a.ts",
            "@x/ui",
        ),
        (r#"{"./b": "./src/a.ts"}"#, "src/a.ts", "@x/ui/b"),
        (
            r#"{"./b.js": {"node": {"import": "./a.ts"}}}"#,
            "a.ts",
            "@x/ui/b.js",
        ),
        (r#"{"./*": "./src/*.ts"}"#, "src/a.ts", "@x/ui/a"),
        (r#"{"./*": "./src/*.ts"}"#, "src/c/a.ts", "@x/ui/c/a"),
        (r#"{"./*.js": "./src/*.ts"}"#, "src/a.ts", "@x/ui/a.js"),
        // The longest text before the star wins, an exact path before all of them.
        (
            r#"{"./*": "./no/*.ts", "./c/*": "./src/*.ts"}"#,
            "src/a.ts",
            "@x/ui/c/a",
        ),
        (
            r#"{"./c/*": "./src/*.ts", "./*": "./no/*.ts"}"#,
            "src/a.ts",
            "@x/ui/c/a",
        ),
        (
            r#"{"./*": "./no/*.ts", "./b": "./a.ts"}"#,
            "a.ts",
            "@x/ui/b",
        ),
    ] {
        let manifest = format!(r#"{{"name": "@x/ui", "exports": {exports}}}"#);
        assert_eq!(ui(&manifest, target, spec, &[]), "edge", "{exports} {spec}");
    }
}

#[test]
fn exports_that_leave_more_or_less_than_one_file() {
    let two = [("libs/ui/b.ts", OLD)];
    for (exports, spec, want) in [
        (r#"{"import": "./a.ts", "require": "./b.ts"}"#, "@x/ui", TWO),
        (r#"{"require": "./b.ts", "import": "./a.ts"}"#, "@x/ui", TWO),
        (
            r#"{".": {"types": "./dist/a.d.ts", "default": "./a.ts"}}"#,
            "@x/ui",
            OPEN,
        ),
        (r#"{"import": "./a.ts", "browser": null}"#, "@x/ui", OPEN),
        ("null", "@x/ui", OPEN),
        ("{}", "@x/ui", OPEN),
        (r#"["./a.ts"]"#, "@x/ui", OPEN),
        (r#"{".": ["./a.ts"]}"#, "@x/ui", OPEN),
        (r#"{"./a": "./a.ts"}"#, "@x/ui", OPEN),
        (r#""./a.ts""#, "@x/ui/a", OPEN),
        (r#"{".": "./a.ts"}"#, "@x/ui/a", OPEN),
        (r#"{".": "./a.ts", "import": "./a.ts"}"#, "@x/ui", OPEN),
        (r#"{"./*": "./*.ts", "./a": null}"#, "@x/ui/a", OPEN),
        (r#"{"./*": "./*.ts", "./c/*": null}"#, "@x/ui/c/a", OPEN),
        (r#"{"./*": "./*/*.ts"}"#, "@x/ui/a", OPEN),
        (r#"{"./*": "./a.ts"}"#, "@x/ui/a", OPEN),
        (r#"{"./*/*": "./*.ts"}"#, "@x/ui/a/a", OPEN),
        (r#"{"./a*": "./a*.ts"}"#, "@x/ui/a", OPEN),
        (r#"{"./": "./"}"#, "@x/ui/a.ts", OPEN),
        (r#""a.ts""#, "@x/ui", OPEN),
        (r#""./a""#, "@x/ui", OPEN),
        (r#""./dist/a.js""#, "@x/ui", OPEN),
        (r#""./../ui/../out.ts""#, "@x/ui", OPEN),
        (r#"{"./*": "./*.ts"}"#, "@x/ui/../out", OPEN),
        (r#"{"./*": "./*.ts"}"#, "@x/ui//a", OPEN),
    ] {
        let manifest = format!(r#"{{"name": "@x/ui", "exports": {exports}}}"#);
        let more = [two[0], ("libs/out.ts", OLD)];
        assert_eq!(ui(&manifest, "a.ts", spec, &more), want, "{exports} {spec}");
    }
}

#[test]
fn a_field_beside_exports_has_to_agree() {
    let more = [("libs/ui/b.ts", OLD)];
    for (fields, want) in [
        (r#""main": "./a.ts""#, "edge"),
        (r#""main": "./dist/a.js""#, "edge"),
        (r#""main": "./b.ts""#, TWO),
        (r#""module": "b""#, TWO),
        (r#""types": "./b.ts""#, TWO),
        (r#""typings": "./b.ts""#, TWO),
        (r#""main": 1"#, OPEN),
        (r#""browser": "./b.ts""#, OPEN),
        (r#""typesVersions": {"*": {"*": ["b.ts"]}}"#, OPEN),
    ] {
        let manifest = format!(r#"{{"name": "@x/ui", "exports": "./a.ts", {fields}}}"#);
        assert_eq!(ui(&manifest, "a.ts", "@x/ui", &more), want, "{fields}");
    }
    // The same for a subpath that an older resolution finds as a file.
    let manifest = r#"{"name": "@x/ui", "exports": {"./b": "./a.ts"}}"#;
    assert_eq!(ui(manifest, "a.ts", "@x/ui/b", &more), TWO);
    assert_eq!(ui(manifest, "a.ts", "@x/ui/b", &[]), "edge");
}

#[test]
fn a_package_without_exports() {
    let more = [("libs/ui/b.ts", OLD)];
    for (fields, target, spec, want) in [
        ("", "index.ts", "@x/ui", "edge"),
        (r#", "main": "./src/a""#, "src/a.ts", "@x/ui", "edge"),
        (r#", "main": "src""#, "src/index.ts", "@x/ui", "edge"),
        (
            r#", "main": "a.ts", "types": "a.ts""#,
            "a.ts",
            "@x/ui",
            "edge",
        ),
        (r#", "main": "a.ts", "types": "b.ts""#, "a.ts", "@x/ui", TWO),
        (r#", "types": "b.ts", "main": "a.ts""#, "a.ts", "@x/ui", TWO),
        (r#", "main": "./dist/a.js""#, "index.ts", "@x/ui", OPEN),
        (
            r#", "main": "a.ts", "types": "dist/a.d.ts""#,
            "a.ts",
            "@x/ui",
            OPEN,
        ),
        (r#", "main": "../ui-b/a.ts""#, "a.ts", "@x/ui", OPEN),
        (r#", "main": ["a.ts"]"#, "a.ts", "@x/ui", OPEN),
        ("", "src/a.ts", "@x/ui/src/a", "edge"),
        ("", "src/index.ts", "@x/ui/src", "edge"),
        (r#", "main": "b.ts""#, "src/a.ts", "@x/ui/src/a.ts", "edge"),
        ("", "src/a.ts", "@x/ui/a", OPEN),
        ("", "src/a.ts", "@x/ui/src/../src/a", OPEN),
        ("", "index.ts", "@x/ui/", OPEN),
        (
            r#", "browser": {"./a.ts": "./b.ts"}"#,
            "a.ts",
            "@x/ui/a",
            OPEN,
        ),
    ] {
        let manifest = format!(r#"{{"name": "@x/ui"{fields}}}"#);
        assert_eq!(ui(&manifest, target, spec, &more), want, "{fields} {spec}");
    }
    // A folder with its own manifest has its own entry.
    let nested = [("libs/ui/src/package.json", r#"{"main": "other.ts"}"#)];
    assert_eq!(
        ui(r#"{"name": "@x/ui"}"#, "src/index.ts", "@x/ui/src", &nested),
        OPEN
    );
}

#[test]
fn a_declaration_beside_its_source_is_not_the_target() {
    let manifest = r#"{"name": "@x/ui", "exports": "./a.d.ts"}"#;
    assert_eq!(ui(manifest, "a.d.ts", "@x/ui", &[]), "edge");
    for source in ["libs/ui/a.ts", "libs/ui/a.tsx", "libs/ui/a.js"] {
        assert_eq!(
            ui(manifest, "a.d.ts", "@x/ui", &[(source, OLD)]),
            OPEN,
            "{source}"
        );
    }
}

#[test]
fn an_alias_comes_first_and_an_unreadable_one_leaves_it_open() {
    let config = r#"{"compilerOptions": {"paths": {"@x/ui": ["./libs/other.ts"]}}}"#;
    let rest = [
        ("apps/a/package.json", APP),
        ("libs/ui/package.json", UI),
        ("libs/ui/index.ts", OLD),
        ("tsconfig.json", config),
        ("apps/a/b.ts", "import '@x/ui';"),
    ];
    let graph = change("libs/other.ts", &rest);
    assert_eq!(edges(&graph), ["apps/a/b.ts libs/other.ts Both"]);
    let broken = [("tsconfig.json", r#"{"extends": "@published/config"}"#)];
    assert_eq!(ui(UI, "index.ts", "@x/ui", &broken), OPEN);
}

#[test]
fn a_package_with_the_name_of_a_builtin_is_open() {
    let run = |own: Files<'_>| {
        let rest = [
            (
                "apps/a/package.json",
                r#"{"dependencies": {"events": "workspace:*"}}"#,
            ),
            ("apps/a/b.ts", "import 'events';"),
        ];
        let graph = change("libs/ui/index.ts", &[&rest[..], own].concat());
        (
            graph.edges.len(),
            graph.counts.imports_external,
            graph.unknown.len(),
        )
    };
    assert_eq!(run(&[]), (0, 1, 0));
    assert_eq!(
        run(&[("libs/ui/package.json", r#"{"name": "events"}"#)]),
        (0, 0, 1)
    );
}

#[test]
fn each_side_has_its_own_manifests() {
    let run = |base: &str, head: &str| {
        let side = |app, text| {
            tree(&[
                ("apps/a/package.json", app),
                ("apps/a/b.ts", "import '@x/ui';"),
                ("libs/ui/package.json", UI),
                ("libs/ui/index.ts", text),
            ])
        };
        let graph = build(&side(base, OLD), &side(head, NEW));
        let open: Vec<_> = graph.unknown.iter().map(|u| (u.reason, u.side)).collect();
        (edges(&graph), open)
    };
    let range = r#"{"dependencies": {"@x/ui": "^1"}}"#;
    let edge = |side| vec![format!("apps/a/b.ts libs/ui/index.ts {side}")];
    let open = Reason::UnresolvedImport;
    assert_eq!(run(APP, APP), (edge("Both"), vec![]));
    assert_eq!(run(range, APP), (edge("Head"), vec![(open, Side::Base)]));
    assert_eq!(run(APP, range), (edge("Base"), vec![(open, Side::Head)]));
}

#[test]
fn the_order_of_the_files_changes_nothing() {
    let files = |text| {
        vec![
            ("package.json", ROOT),
            ("apps/a/package.json", APP),
            ("apps/a/b.ts", "import '@x/ui';\nimport '@x/two';"),
            ("libs/ui/package.json", UI),
            ("libs/ui/index.ts", text),
            ("libs/t/package.json", r#"{"name": "@x/two"}"#),
            ("libs/u/package.json", r#"{"name": "@x/two"}"#),
        ]
    };
    let (old, new) = (files(OLD), files(NEW));
    let one = to_compact_string(&build(&tree(&old), &tree(&new)));
    let back = |files: &[(&'static str, &'static str)]| {
        tree(&files.iter().rev().copied().collect::<Vec<_>>())
    };
    assert_eq!(one, to_compact_string(&build(&back(&old), &back(&new))));
}

#[test]
fn a_published_package_stays_external() {
    let graph = change(
        "libs/ui/index.ts",
        &[
            ("package.json", ROOT),
            (
                "apps/a/package.json",
                r#"{"dependencies": {"@y/ui": "*", "react": "^19"}}"#,
            ),
            ("libs/ui/package.json", UI),
            ("apps/a/b.ts", "import '@y/ui';\nimport 'react';"),
        ],
    );
    assert_eq!((graph.edges.len(), graph.counts.imports_external), (0, 2));
    assert!(graph.unknown.is_empty());
}

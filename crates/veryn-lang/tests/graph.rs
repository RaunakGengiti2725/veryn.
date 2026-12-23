use std::{
    collections::BTreeMap,
    sync::Arc,
    time::{Duration, Instant},
};
use veryn_core::{
    canon::to_compact_string,
    id::{ContentDigest, RepoPath},
    snapshot::{CapturedPath, SkipReason},
};
use veryn_lang::graph::{
    Change, Graph, HunksState, ImportersState, MAX_CHANGED_FILES, MAX_FILE_BYTES, MAX_HUNK_LINES,
    Node, Reason, Side, SymbolsState, Tree, build, build_until,
};
use veryn_lang::universal::{REGISTRY, SourceKind, classify};

type Files<'a> = &'a [(&'a str, &'a str)];

fn path(text: &str) -> RepoPath {
    RepoPath::new(text).unwrap()
}

fn tree(files: Files<'_>) -> Tree {
    let mut tree = Tree::new();
    for (name, text) in files {
        tree.insert(path(name), text.as_bytes());
    }
    tree
}

/// Files of `rest` are the same on both sides.
fn graph(base: Files<'_>, head: Files<'_>, rest: Files<'_>) -> Graph {
    build(&tree(&[base, rest].concat()), &tree(&[head, rest].concat()))
}

fn node<'g>(graph: &'g Graph, id: &str) -> &'g Node {
    graph.nodes.iter().find(|n| n.id == id).unwrap()
}

fn hops(graph: &Graph) -> BTreeMap<&str, u32> {
    graph.nodes.iter().map(|n| (n.id.as_str(), n.hop)).collect()
}

fn edges(graph: &Graph) -> Vec<(&str, &str, Side, u32)> {
    graph
        .edges
        .iter()
        .map(|e| (e.from.as_str(), e.to.as_str(), e.side, e.line))
        .collect()
}

fn unknown(graph: &Graph) -> Vec<(&str, u32, Reason, Side)> {
    graph
        .unknown
        .iter()
        .map(|u| (u.path.as_str(), u.line, u.reason, u.side))
        .collect()
}

const OLD: &str = "export function pay() { return 1; }\n";
const NEW: &str = "export function pay() { return 2; }\n";

#[test]
fn importers_at_one_and_two_hops_in_each_script_language() {
    for ext in ["ts", "tsx", "js", "jsx", "mjs"] {
        // Only an explicit suffix finds some of these files.
        let (a, b, c, d) = (
            format!("src/a.{ext}"),
            format!("src/b.{ext}"),
            format!("lib/c.{ext}"),
            format!("d.{ext}"),
        );
        let rest = [
            (
                b.as_str(),
                format!("import {{ pay }} from './a.{ext}';\nexport const b = () => pay();\n"),
            ),
            (c.as_str(), format!("\nimport '../src/b.{ext}';\n")),
            (d.as_str(), format!("import './lib/c.{ext}';\n")),
        ];
        let rest: Vec<_> = rest.iter().map(|(p, t)| (*p, t.as_str())).collect();
        let graph = graph(&[(&a, OLD)], &[(&a, NEW)], &rest);
        assert_eq!(
            hops(&graph),
            BTreeMap::from([(a.as_str(), 0), (b.as_str(), 1), (c.as_str(), 2)]),
            "{ext}"
        );
        assert_eq!(
            edges(&graph),
            [
                (c.as_str(), b.as_str(), Side::Both, 2),
                (b.as_str(), a.as_str(), Side::Both, 1),
            ]
        );
        assert_eq!(
            (graph.counts.callers_hop1, graph.counts.callers_hop2),
            (1, 1)
        );
        assert_eq!(graph.counts.files_scanned, 4);
        assert_eq!(node(&graph, &b).change, Change::None);
        assert!(graph.unknown.is_empty());
    }
}

#[test]
fn every_import_form_is_an_edge() {
    for source in [
        "import './a';",
        "import a from './a';",
        "import type { A } from './a';",
        "export * from './a';",
        "export { pay } from './a';",
        "import a = require('./a');",
        "const a = require('./a');",
        "const a = import('./a');",
        "const a = import(`./a`);",
        "type A = import('./a').A;",
        "type A = import /* here */ ('./a').A;",
    ] {
        let graph = graph(&[("a.ts", OLD)], &[("a.ts", NEW)], &[("b.ts", source)]);
        assert_eq!(edges(&graph), [("b.ts", "a.ts", Side::Both, 1)], "{source}");
        assert!(graph.unknown.is_empty(), "{source}");
    }
}

/// The names on the edge that leads to a file.
fn names<'g>(graph: &'g Graph, to: &str) -> Vec<&'g str> {
    let edge = graph.edges.iter().find(|e| e.to == to).unwrap();
    edge.names.iter().map(String::as_str).collect()
}

#[test]
fn an_edge_has_the_names_that_a_script_takes() {
    let old = "export function pay() { return 1; }\nexport function refund() {}\n";
    let new = "export function pay() { return 2; }\nexport function refund() {}\n";
    for (source, wanted) in [
        ("import { pay } from './a';", vec!["pay"]),
        (
            "import { refund as r, pay } from './a';",
            vec!["pay", "refund"],
        ),
        (
            "import {\n  refund,\n  pay,\n} from './a';",
            vec!["pay", "refund"],
        ),
        ("import type { Till } from './a';", vec!["Till"]),
        ("import { pay, type Till } from './a';", vec!["Till", "pay"]),
        ("import { 'to pay' as p } from './a';", vec!["to pay"]),
        ("export { pay as charge } from './a';", vec!["pay"]),
        (
            "import { pay as p } from './a';\nexport { p };",
            vec!["pay"],
        ),
        ("import * as p from './a';\nexport { p };", vec![]),
        ("type A = import('./a').Till;", vec!["Till"]),
        ("type A = import('./a').Till.Row;", vec!["Till"]),
        ("type A = typeof import('./a').pay;", vec!["pay"]),
        (
            "const { pay, refund: r } = require('./a');",
            vec!["pay", "refund"],
        ),
        (
            "const { 'pay': { name }, refund = 1 } = require('./a');",
            vec!["pay", "refund"],
        ),
        ("const p = require('./a').pay;", vec!["pay"]),
        ("(require('./a')).pay.call(1);", vec!["pay"]),
        ("const { pay } = await import('./a');", vec!["pay"]),
        ("(await import('./a')).pay();", vec!["pay"]),
        // Several imports of one file, also under two specifiers.
        (
            "import { pay } from './a';\nimport { refund } from './a';",
            vec!["pay", "refund"],
        ),
        (
            "import { pay } from './a'; import { refund } from './a';",
            vec!["pay", "refund"],
        ),
        (
            "import { pay } from './a';\nimport { refund } from './a.js';",
            vec!["pay", "refund"],
        ),
        // This one takes nothing, so the list stays complete.
        ("import './a';\nimport { pay } from './a';", vec!["pay"]),
        ("import './a';", vec![]),
        ("import {} from './a';", vec![]),
        // The whole module, or something that is not in sight.
        ("import * as a from './a';", vec![]),
        ("import a = require('./a');", vec![]),
        ("export * from './a';", vec![]),
        ("export * as a from './a';", vec![]),
        ("type A = typeof import('./a');", vec![]),
        ("const a = require('./a');", vec![]),
        ("require('./a')();", vec![]),
        ("require('./a')[key];", vec![]),
        ("const { pay, ...others } = require('./a');", vec![]),
        ("const { pay, [key]: other } = require('./a');", vec![]),
        ("const [pay] = require('./a');", vec![]),
        ("const a = await import('./a');", vec![]),
        // Names of the promise and not of the module.
        ("import('./a').then((a) => a.pay());", vec![]),
        ("const { then } = import('./a');", vec![]),
        // One of the names would read as the only one.
        (
            "import * as a from './a';\nimport { pay } from './a';",
            vec![],
        ),
        ("export * from './a';\nexport { pay } from './a';", vec![]),
        (
            "const { pay } = require('./a'), a = require('./a');",
            vec![],
        ),
    ] {
        let graph = graph(&[("a.ts", old)], &[("a.ts", new)], &[("b.ts", source)]);
        assert_eq!(names(&graph, "a.ts"), wanted, "{source}");
        assert!(graph.unknown.is_empty(), "{source}");
    }
}

#[test]
fn a_name_is_the_one_that_the_imported_script_uses() {
    let function = "export default function pay() {}";
    for (name, text, source, wanted) in [
        ("a.ts", function, "import p from './a';", vec!["pay"]),
        (
            "a.ts",
            function,
            "import { default as p } from './a';",
            vec!["pay"],
        ),
        (
            "a.ts",
            function,
            "import p from './a';\nexport { p };",
            vec!["pay"],
        ),
        (
            "a.ts",
            function,
            "export { default } from './a';",
            vec!["pay"],
        ),
        (
            "a.ts",
            function,
            "const p = require('./a').default;",
            vec!["pay"],
        ),
        (
            "a.ts",
            function,
            "const { default: p } = await import('./a');",
            vec!["pay"],
        ),
        (
            "a.tsx",
            "export default class Till {}",
            "import p from './a';",
            vec!["Till"],
        ),
        (
            "a.js",
            "const pay = 1;\nexport default pay;",
            "import p from './a';",
            vec!["pay"],
        ),
        (
            "a.ts",
            "function pay() {}\nexport { pay as default };",
            "import p from './a';",
            vec!["pay"],
        ),
        // Another function has the name of the export.
        (
            "a.ts",
            "function charge() {}\nfunction pay() {}\nexport { pay as charge };",
            "import { charge } from './a';",
            vec!["pay"],
        ),
        // The file has no name of its own for these.
        (
            "a.ts",
            "export default () => 1;",
            "import p from './a';",
            vec!["default"],
        ),
        (
            "a.ts",
            "export { default } from 'node:fs';",
            "import p from './a';",
            vec!["default"],
        ),
        (
            "a.ts",
            "export { rm as pay } from 'node:fs';",
            "import { pay } from './a';",
            vec!["pay"],
        ),
        (
            "a.ts",
            "export default interface Till {}\nexport default function pay() {}",
            "import p from './a';",
            vec!["default"],
        ),
        // Without a default export this name stands for the whole file.
        (
            "a.js",
            "module.exports = { pay };",
            "import a from './a';",
            vec![],
        ),
        (
            "a.js",
            "module.exports = { pay };",
            "import { pay } from './a';",
            vec!["pay"],
        ),
        (
            "a.ts",
            "export const pay = 1;",
            "import a from './a';",
            vec![],
        ),
        ("a.css", ".pay {}", "import a from './a.css';", vec![]),
        // A file that does not parse has no table of exports.
        (
            "a.ts",
            "export default function pay( {",
            "import a from './a';",
            vec![],
        ),
        (
            "a.ts",
            "export function pay( {",
            "import { pay } from './a';",
            vec!["pay"],
        ),
    ] {
        let graph = graph(&[], &[(name, text)], &[("b.ts", source)]);
        assert_eq!(names(&graph, name), wanted, "{text} | {source}");
    }
}

#[test]
fn names_come_from_the_side_of_the_line() {
    let two = "import { pay, refund } from './a';";
    let one = "\nimport { pay } from './a';";
    let graph_of = |base, head| {
        graph(
            &[("a.ts", OLD), ("b.ts", base)],
            &[("a.ts", NEW), ("b.ts", head)],
            &[],
        )
    };
    let found = |graph: &Graph| {
        let edge = &graph.edges[0];
        (edge.side, edge.line, edge.names.join(","))
    };
    assert_eq!(
        found(&graph_of(two, one)),
        (Side::Both, 2, "pay".to_owned())
    );
    assert_eq!(
        found(&graph_of(one, two)),
        (Side::Both, 1, "pay,refund".to_owned())
    );
    assert_eq!(
        found(&graph_of(two, "")),
        (Side::Base, 1, "pay,refund".to_owned())
    );
    // The names of a deleted file, and between two untouched ones.
    let rest = [
        ("b.ts", "import { pay } from './a';\nexport const b = pay;"),
        ("c.ts", "import { b } from './b';"),
    ];
    let gone = graph(&[("a.ts", OLD)], &[], &rest);
    assert_eq!(
        (names(&gone, "a.ts"), names(&gone, "b.ts")),
        (vec!["pay"], vec!["b"])
    );
    // The export gets another declaration, so its importer uses that one.
    let old = "export default function pay() {}";
    let new = "export default function charge() {}";
    let moved = graph(
        &[("a.ts", old)],
        &[("a.ts", new)],
        &[("b.ts", "import p from './a';")],
    );
    assert_eq!(names(&moved, "a.ts"), ["charge"]);
}

#[test]
fn an_edge_has_the_names_that_a_python_file_takes() {
    let init = "VERSION = 1\nLIMIT = 2\n";
    let pay = "def refund():\n    return 1\n\n\nclass Till:\n    pass\n";
    let changed = pay.replace("1", "2");
    // Every one of them runs the initializer. Only some take a name from it.
    for (source, kind, of_init, of_pay) in [
        (
            "from pkg.pay import refund\n",
            "passage",
            vec![],
            vec!["refund"],
        ),
        (
            "from pkg.pay import refund as r, Till\n",
            "passage",
            vec![],
            vec!["Till", "refund"],
        ),
        (
            "from pkg.pay import (\n    refund,\n    Till,\n)\n",
            "passage",
            vec![],
            vec!["Till", "refund"],
        ),
        (
            "from pkg.pay import refund\nfrom pkg.pay import Till\n",
            "passage",
            vec![],
            vec!["Till", "refund"],
        ),
        // The whole module, alone or beside some of its names.
        ("import pkg.pay\n", "passage", vec![], vec![]),
        ("from pkg.pay import *\n", "passage", vec![], vec![]),
        ("from pkg import pay\n", "passage", vec![], vec![]),
        (
            "from pkg.pay import refund\nimport pkg.pay\n",
            "passage",
            vec![],
            vec![],
        ),
        // Each name belongs to the file that it comes from.
        (
            "from pkg import VERSION, pay\n",
            "import",
            vec!["VERSION"],
            vec![],
        ),
        (
            "from pkg import LIMIT, VERSION\nfrom pkg.pay import refund\n",
            "import",
            vec!["LIMIT", "VERSION"],
            vec!["refund"],
        ),
    ] {
        let graph = graph(
            &[("pkg/__init__.py", init), ("pkg/pay.py", pay)],
            &[
                ("pkg/__init__.py", &init.replace("1", "3")),
                ("pkg/pay.py", &changed),
            ],
            &[("app.py", source)],
        );
        let edge = |to| graph.edges.iter().find(|e| e.to == to).unwrap();
        assert_eq!(edge("pkg/__init__.py").kind, kind, "{source}");
        assert_eq!(edge("pkg/pay.py").kind, "import", "{source}");
        assert_eq!(names(&graph, "pkg/__init__.py"), of_init, "{source}");
        assert_eq!(names(&graph, "pkg/pay.py"), of_pay, "{source}");
        assert!(graph.unknown.is_empty(), "{source}");
    }
}

/// The names on the edges that lead from one file to others, `-` without an edge.
fn taken(graph: &Graph, from: &str, to: &[&str]) -> Vec<String> {
    let edge = |to: &&str| graph.edges.iter().find(|e| e.from == from && e.to == *to);
    to.iter()
        .map(|to| edge(to).map_or("-".to_owned(), |e| format!("{} {:?}", e.kind, e.names)))
        .collect()
}

#[test]
fn names_beside_an_import_with_two_meanings_are_not_the_only_ones() {
    let old = "def refund():\n    return 1\n";
    let new = "def refund():\n    return 2\n";
    let to = ["pkg/__init__.py", "pkg/pay.py"];
    // The initializer can hide the module of that name, so `pay` is one or the other.
    let open = "from os import *\nLIMIT = 2\n";
    let listed = "__all__ = ['pay']\nLIMIT = 2\n";
    let plain = "__all__ = ['LIMIT']\nLIMIT = 2\n";
    let loads = "from .pay import refund\nLIMIT = 2\n";
    for (init, source, wanted, gaps) in [
        (
            open,
            "from pkg import LIMIT, pay\nfrom pkg.pay import refund\n",
            ["import []", "import []"],
            1,
        ),
        (
            open,
            "from pkg.pay import refund\nfrom pkg import pay\n",
            ["passage []", "import []"],
            1,
        ),
        // Alone it is no edge to the module. It runs the initializer in both meanings.
        (open, "from pkg import pay\n", ["passage []", "-"], 1),
        (
            open,
            "from pkg import LIMIT\nfrom pkg.pay import refund\n",
            [r#"import ["LIMIT"]"#, r#"import ["refund"]"#],
            0,
        ),
        // The star loads the modules that the package lists.
        (
            listed,
            "from pkg import *\nfrom pkg.pay import refund\n",
            ["import []", "import []"],
            1,
        ),
        (
            plain,
            "from pkg import *\nfrom pkg.pay import refund\n",
            ["import []", r#"import ["refund"]"#],
            0,
        ),
        // Here `pay` is the module itself and no name in it.
        (
            loads,
            "from pkg import pay\n",
            ["passage []", "import []"],
            0,
        ),
        // An import that leads to no file at all takes nothing from this one.
        (
            plain,
            "import gone\nfrom pkg.pay import refund\n",
            ["passage []", r#"import ["refund"]"#],
            1,
        ),
    ] {
        let graph = graph(
            &[(to[0], init), (to[1], old)],
            &[(to[0], &init.replace("2", "3")), (to[1], new)],
            &[
                ("app.py", source),
                ("other.py", "from pkg.pay import refund\n"),
            ],
        );
        assert_eq!(taken(&graph, "app.py", &to), wanted, "{init} | {source}");
        assert_eq!(unknown(&graph).len(), gaps, "{init} | {source}");
        // It says nothing about the next importer.
        let next = taken(&graph, "other.py", &to[1..]);
        assert_eq!(next, [r#"import ["refund"]"#], "{init} | {source}");
    }
    // The names are those of the new version, so only its imports count.
    let (doubt, clear) = (
        "from pkg import pay\nfrom pkg.pay import refund\n",
        "from pkg.pay import refund\n",
    );
    for (base, head, wanted) in [
        (doubt, clear, r#"import ["refund"]"#),
        (clear, doubt, "import []"),
    ] {
        let graph = graph(
            &[(to[1], old), ("app.py", base)],
            &[(to[1], new), ("app.py", head)],
            &[(to[0], open)],
        );
        assert_eq!(taken(&graph, "app.py", &to[1..]), [wanted], "{head}");
    }
    // An importer with a new name is read under the old one, before the file in doubt.
    let graph = graph(
        &[("a.py", clear), (to[1], old)],
        &[("z.py", clear)],
        &[(to[0], open), ("app.py", doubt)],
    );
    assert_eq!(taken(&graph, "app.py", &to[1..]), ["import []"]);
    assert_eq!(taken(&graph, "z.py", &to[1..]), [r#"import ["refund"]"#]);
}

#[test]
fn unsettled_imports_are_listed_and_never_drawn() {
    for (source, reason) in [
        ("import './gone';", Reason::UnresolvedImport),
        ("import '/a';", Reason::UnresolvedImport),
        ("import '../../a';", Reason::UnresolvedImport),
        ("import '@/a';", Reason::UnresolvedImport),
        ("import 'undeclared';", Reason::UnresolvedImport),
        ("import 'virtual:a';", Reason::UnresolvedImport),
        ("import('./' + name);", Reason::DynamicImport),
        ("import(`./${name}`);", Reason::DynamicImport),
        ("require(name);", Reason::DynamicImport),
        // Not the function of the module system.
        (
            "function require(x: string) {} require('./a');",
            Reason::DynamicImport,
        ),
        ("import { from './a';", Reason::ParseError),
    ] {
        let graph = graph(&[("a.ts", OLD)], &[("a.ts", NEW)], &[("b.ts", source)]);
        assert_eq!(
            unknown(&graph),
            [("b.ts", 1, reason, Side::Both)],
            "{source}"
        );
        assert!(graph.edges.is_empty(), "{source}");
        assert_eq!(hops(&graph), BTreeMap::from([("a.ts", 0)]), "{source}");
        let imports = u32::from(reason != Reason::ParseError);
        assert_eq!(graph.counts.imports_unknown, imports);
        assert_eq!(graph.counts.files_skipped, 1 - imports);
    }
}

#[test]
fn only_declared_packages_and_builtins_are_external() {
    let manifest = r#"{"name": "app", "dependencies": {"react": "1", "@scope/kit": "1"},
        "devDependencies": {"@types/pg": "1", "own": "*"}}"#;
    let rest = [
        ("package.json", manifest),
        ("packages/own/package.json", r#"{"name": "own"}"#),
        (
            "src/b.ts",
            "import 'react';\nimport 'react/jsx-runtime';\nimport '@scope/kit/x';\nimport 'pg';\n\
             import 'node:fs';\nimport 'fs/promises';\nimport 'own';\nimport 'other';\n",
        ),
    ];
    let graph = graph(&[], &[], &rest);
    assert_eq!(graph.counts.imports_external, 6);
    assert_eq!(
        unknown(&graph),
        [
            ("src/b.ts", 7, Reason::UnresolvedImport, Side::Both),
            ("src/b.ts", 8, Reason::UnresolvedImport, Side::Both),
        ]
    );
    assert!(graph.nodes.is_empty());
}

#[test]
fn a_dependency_that_points_into_the_project_is_never_external() {
    let importer = ("app/b.ts", "import 'ui';\n");
    let open = [("app/b.ts", 1, Reason::UnresolvedImport, Side::Both)];
    for version in [
        "file:../ui-lib",
        "link:../ui-lib",
        "portal:../ui-lib",
        "workspace:*",
        "workspace:../ui-lib",
        " file:../ui-lib",
        " ../ui-lib",
        "../ui-lib",
        "./ui-lib",
        "/ui-lib",
        "~/ui-lib",
        "patch:ui@1#./ui.patch",
    ] {
        for list in ["dependencies", "devDependencies", "peerDependencies"] {
            let manifest = format!(r#"{{"{list}": {{"ui": "{version}"}}}}"#);
            // The package has another name, and one manifest cannot be read.
            for own in [r#"{"name": "ui-lib"}"#, r#"{"name": "ui", "#] {
                let graph = graph(
                    &[],
                    &[],
                    &[
                        ("app/package.json", &manifest),
                        ("ui-lib/package.json", own),
                        ("ui-lib/index.ts", OLD),
                        importer,
                    ],
                );
                assert_eq!(graph.counts.imports_external, 0, "{list} {version}");
                assert_eq!(unknown(&graph), open, "{list} {version}");
            }
        }
    }
    for version in [
        "^19",
        "~1.2",
        "*",
        "",
        "latest",
        "1 - 2",
        "npm:other@1",
        "catalog:",
        "owner/ui",
        "github:owner/ui",
        "git+ssh://git@host/ui.git",
        "https://host/ui.tgz",
    ] {
        let manifest = format!(r#"{{"dependencies": {{"ui": "{version}"}}}}"#);
        let graph = graph(&[], &[], &[("app/package.json", &manifest), importer]);
        assert_eq!(graph.counts.imports_external, 1, "{version}");
        assert!(graph.unknown.is_empty(), "{version}");
    }
}

#[test]
fn one_local_declaration_outweighs_the_others() {
    let importer = ("app/b.ts", "import 'ui';\n");
    for (outer, inner) in [
        (
            r#"{"dependencies": {"ui": "file:lib"}}"#,
            r#"{"dependencies": {"ui": "1"}}"#,
        ),
        (
            r#"{"dependencies": {"ui": "1"}}"#,
            r#"{"dependencies": {"ui": "file:lib"}}"#,
        ),
        (
            "{}",
            r#"{"devDependencies": {"ui": "workspace:*"}, "peerDependencies": {"ui": "1"}}"#,
        ),
        (
            "{}",
            r#"{"dependencies": {"ui": "1", "@types/ui": "link:../types"}}"#,
        ),
        ("{}", r#"{"dependencies": {"ui": 1}}"#),
    ] {
        let graph = graph(
            &[],
            &[],
            &[
                ("package.json", outer),
                ("app/package.json", inner),
                importer,
            ],
        );
        assert_eq!(graph.counts.imports_external, 0, "{outer} {inner}");
        assert_eq!(
            unknown(&graph),
            [("app/b.ts", 1, Reason::UnresolvedImport, Side::Both)]
        );
    }
}

#[test]
fn an_alias_still_leads_into_a_package_of_the_workspace() {
    let graph = graph(
        &[("ui-lib/index.ts", OLD)],
        &[("ui-lib/index.ts", NEW)],
        &[
            (
                "app/package.json",
                r#"{"dependencies": {"ui": "workspace:*"}}"#,
            ),
            (
                "tsconfig.json",
                r#"{"compilerOptions": {"paths": {"ui": ["./ui-lib/index.ts"]}}}"#,
            ),
            ("app/b.ts", "import 'ui';\n"),
        ],
    );
    assert_eq!(
        edges(&graph),
        [("app/b.ts", "ui-lib/index.ts", Side::Both, 1)]
    );
    assert!(graph.unknown.is_empty());
}

#[test]
fn a_long_flat_file_keeps_its_imports() {
    let icons = "<path d='M0 0' />\n".repeat(400);
    let jsx = format!("import './a';\nexport const I = () => <svg>\n{icons}</svg>;\n");
    let list = format!(
        "import './a';\nexport const L = [{}];\n",
        "'x',".repeat(2_000)
    );
    // Without a semicolon or a block the whole file is one path.
    let lines: Vec<_> = (0..400).map(|i| format!("const a{i} = f({i})")).collect();
    let bare = format!("import './a'\n{}\n", lines.join("\n"));
    let rows = [
        ("b.tsx", &jsx),
        ("b.jsx", &jsx),
        ("b.ts", &list),
        ("b.js", &list),
        ("b.mjs", &bare),
        ("b.mts", &bare),
    ];
    for (name, text) in rows {
        let graph = graph(&[("a.ts", OLD)], &[("a.ts", NEW)], &[(name, text)]);
        assert_eq!(edges(&graph), [(name, "a.ts", Side::Both, 1)]);
        assert!(graph.unknown.is_empty(), "{name}");
        assert_eq!(graph.counts.files_skipped, 0, "{name}");
    }
}

/// In the block the lexer looks through all the comments below each line, so twice the
/// lines are four times the work.
fn comments_in_a_block(lines: usize) -> String {
    format!("import a\nif a:\n f()\n{}", " #\n".repeat(lines))
}

/// Ordinary code, about one step of the parser for four lines.
fn calls(lines: usize) -> String {
    format!("import a\n{}", "f(1)\n".repeat(lines))
}

#[test]
fn the_work_decides_whether_a_file_is_read_and_not_the_time() {
    // The last two stand on both sides of the limit for reads. The one that is read needs
    // more than the 200 ms that a clock allowed before, even with optimization.
    for (text, read) in [
        (calls(40_000), true),
        (calls(90_000), false),
        (comments_in_a_block(7_000), true),
        (comments_in_a_block(10_000), false),
    ] {
        let graph = graph(
            &[("a.py", "A = 1\n")],
            &[("a.py", "A = 2\n")],
            &[("b.py", &text)],
        );
        if read {
            assert_eq!(edges(&graph), [("b.py", "a.py", Side::Both, 1)]);
            assert!(graph.unknown.is_empty());
        } else {
            assert!(graph.edges.is_empty());
            assert_eq!(unknown(&graph), [("b.py", 1, Reason::Limit, Side::Both)]);
        }
    }
}

#[test]
fn a_changed_file_that_needs_too_much_work_keeps_its_hunks() {
    let base = comments_in_a_block(10_000);
    let graph = graph(
        &[("b.py", &base)],
        &[("b.py", &format!("{base}f()\n"))],
        &[],
    );
    let node = node(&graph, "b.py");
    assert_eq!(node.symbols_state, SymbolsState::NotSupported);
    assert!(node.symbols.is_empty());
    assert_eq!(
        (node.hunks.len(), node.hunks_state),
        (1, HunksState::Complete)
    );
    assert_eq!(unknown(&graph), [("b.py", 1, Reason::Limit, Side::Both)]);
}

#[test]
fn a_file_above_the_nesting_limit_is_a_limit_and_not_a_parse_error() {
    let deep = format!("import './a';\n{}a;\n", "!".repeat(40_000));
    let brackets = format!(
        "import './a';\n{}{};\n",
        "[".repeat(2_000),
        "]".repeat(2_000)
    );
    for (text, reason) in [
        (deep.as_str(), Reason::Limit),
        (brackets.as_str(), Reason::Limit),
        ("import './a';\nlet = = ;\n", Reason::ParseError),
    ] {
        let graph = graph(&[("a.ts", OLD)], &[("a.ts", NEW)], &[("b.ts", text)]);
        assert!(graph.edges.is_empty());
        assert_eq!(unknown(&graph), [("b.ts", 1, reason, Side::Both)]);
    }
}

#[test]
fn aliases_lead_to_files_that_the_resolver_finds() {
    let change = |config: Files<'_>, spec: &str| {
        let source = format!("import '{spec}';");
        let rest = [config, &[("web/app/b.ts", source.as_str())]].concat();
        let graph = graph(&[("web/src/a.ts", OLD)], &[("web/src/a.ts", NEW)], &rest);
        (graph.edges.len(), graph.counts.imports_unknown)
    };
    let paths = r#"{ // comment
        "compilerOptions": {"paths": {"@/*": ["./src/*"], "exact": ["./src/a.ts"], "$x/*": ["../../*"],
            "two/*": ["./none/*", "./src/*"],}},
    }"#;
    let config = [("web/tsconfig.json", paths)];
    for spec in ["@/a", "exact", "two/a"] {
        assert_eq!(change(&config, spec), (1, 0), "{spec}");
    }
    for spec in ["@/none", "@/../../a", "$x/a", "exactly", "src/a"] {
        assert_eq!(change(&config, spec), (0, 1), "{spec}");
    }
    let base_url = [(
        "web/tsconfig.json",
        r#"{"compilerOptions": {"baseUrl": "."}}"#,
    )];
    assert_eq!(change(&base_url, "src/a"), (1, 0));
    // The nearest configuration counts, and its targets start at the file that holds them.
    let own = r#"{"extends": "../base", "compilerOptions": {}}"#;
    let base = r#"{"compilerOptions": {"paths": {"@/*": ["./web/src/*"]}}}"#;
    assert_eq!(
        change(&[("web/tsconfig.json", own), ("base.json", base)], "@/a"),
        (1, 0)
    );
    assert_eq!(
        change(&[("base.json", base), ("web/tsconfig.json", "{}")], "@/a"),
        (0, 1)
    );
    // A configuration that cannot be read completely settles nothing.
    let missing = r#"{"extends": "../gone", "compilerOptions": {"paths": {"@/*": ["./src/*"]}}}"#;
    assert_eq!(change(&[("web/tsconfig.json", missing)], "@/a"), (0, 1));
    let cycle = r#"{"extends": "./tsconfig.json"}"#;
    assert_eq!(change(&[("web/tsconfig.json", cycle)], "@/a"), (0, 1));
    // So does one that extends a published configuration. One inside the project is read.
    let shared = r#"{"extends": "@acme/config/base.json"}"#;
    let outside = paths.replacen('{', r#"{"extends": "@acme/config/base.json","#, 1);
    assert_eq!(
        change(&[("web/tsconfig.json", outside.as_str())], "@/a"),
        (0, 1)
    );
    assert_eq!(change(&[("web/tsconfig.json", "{")], "@/a"), (0, 1));
    // Two files, from one configuration or from two, are no answer.
    let hits = r#"{"compilerOptions": {"paths": {"@/*": ["./src/*", "./other/*"]}}}"#;
    let other = r#"{"compilerOptions": {"paths": {"@/*": ["./other/*"]}}}"#;
    let twin = ("web/other/a.ts", OLD);
    assert_eq!(change(&[("web/tsconfig.json", hits)], "@/a"), (1, 0));
    assert_eq!(change(&[("web/tsconfig.json", hits), twin], "@/a"), (0, 1));
    let rivals = [config[0], ("web/tsconfig.app.json", other)];
    assert_eq!(change(&rivals, "@/a"), (1, 0));
    assert_eq!(change(&[rivals[0], rivals[1], twin], "@/a"), (0, 1));
    // But each of them may give what the import takes.
    for (alias, wanted) in [(hits, "import []"), (other, r#"import ["pay"]"#)] {
        let source = "import * as a from '@/a';\nimport { pay } from './a';";
        let rest = [("web/tsconfig.json", alias), twin, ("web/src/b.ts", source)];
        let graph = graph(&[("web/src/a.ts", OLD)], &[("web/src/a.ts", NEW)], &rest);
        let found = taken(&graph, "web/src/b.ts", &["web/src/a.ts"]);
        assert_eq!(found, [wanted], "{alias}");
    }
    let inside = [
        ("web/tsconfig.json", shared),
        ("config/package.json", r#"{"name": "@acme/config"}"#),
        (
            "config/base.json",
            r#"{"compilerOptions": {"paths": {"@/*": ["../web/src/*"]}}}"#,
        ),
    ];
    assert_eq!(change(&inside, "@/a"), (1, 0));
}

#[test]
fn a_file_of_the_project_wins_over_a_package_of_the_same_name() {
    let rest = [
        (
            "package.json",
            r#"{"dependencies": {"config": "1", "util": "1"}}"#,
        ),
        (
            "tsconfig.json",
            r#"{"compilerOptions": {"baseUrl": "src"}}"#,
        ),
        ("src/util.ts", OLD),
        ("b.ts", "import 'config';\nimport 'util';"),
    ];
    let graph = graph(&[("src/config.ts", OLD)], &[("src/config.ts", NEW)], &rest);
    assert_eq!(edges(&graph), [("b.ts", "src/config.ts", Side::Both, 1)]);
    assert_eq!(
        (graph.counts.imports_external, graph.counts.imports_unknown),
        (0, 0)
    );
}

#[test]
fn the_nearest_configuration_decides() {
    let paths = r#"{"compilerOptions": {"paths": {"@/*": ["./src/*"]}}}"#;
    let rest = [
        ("one/tsconfig.json", paths),
        ("two/tsconfig.json", paths),
        ("tsconfig.json", paths),
        ("two/src/a.ts", OLD),
        ("one/b.ts", "import '@/a';"),
        ("two/b.ts", "import '@/a';"),
    ];
    let graph = graph(&[("one/src/a.ts", OLD)], &[("one/src/a.ts", NEW)], &rest);
    assert_eq!(edges(&graph), [("one/b.ts", "one/src/a.ts", Side::Both, 1)]);
}

#[test]
fn an_emitted_name_means_its_source_only_in_typescript() {
    let run = |importer| {
        graph(
            &[("a.ts", OLD)],
            &[("a.ts", NEW)],
            &[(importer, "import './a.js';")],
        )
    };
    assert_eq!(edges(&run("b.ts")).len(), 1);
    assert_eq!(edges(&run("b.tsx")).len(), 1);
    let script = run("b.js");
    assert!(script.edges.is_empty());
    assert_eq!(script.counts.imports_unknown, 1);
    // An existing file of that name wins.
    let both = graph(
        &[("a.ts", OLD)],
        &[("a.ts", NEW)],
        &[("a.js", OLD), ("b.ts", "import './a.js';")],
    );
    assert!(both.edges.is_empty());
}

#[test]
fn a_new_file_can_take_over_an_import_of_an_untouched_one() {
    let rest = [("a/index.ts", OLD), ("b.ts", "import './a';")];
    let graph = graph(&[], &[("a.ts", NEW)], &rest);
    assert_eq!(edges(&graph), [("b.ts", "a.ts", Side::Head, 1)]);
}

#[test]
fn star_exports_index_files_cycles_and_several_importers() {
    let rest = [
        ("src/index.ts", "export * from './a';"),
        ("app.ts", "import { pay } from './src';"),
        ("src/x.ts", "import './a'; import './y';"),
        ("src/y.ts", "import './x';"),
    ];
    // The changed file imports a file that imports it.
    let new = format!("import './x';\n{NEW}");
    let graph = graph(&[("src/a.ts", OLD)], &[("src/a.ts", &new)], &rest);
    assert_eq!(
        hops(&graph),
        BTreeMap::from([
            ("app.ts", 2),
            ("src/a.ts", 0),
            ("src/index.ts", 1),
            ("src/x.ts", 1),
            ("src/y.ts", 2),
        ])
    );
    assert!(edges(&graph).contains(&("src/a.ts", "src/x.ts", Side::Head, 1)));
}

#[test]
fn importers_of_a_deleted_file_come_from_the_base() {
    let rest = [("b.ts", "import './a';"), ("c.ts", "import './b';")];
    let graph = graph(&[("a.ts", OLD)], &[], &rest);
    assert_eq!(
        hops(&graph),
        BTreeMap::from([("a.ts", 0), ("b.ts", 1), ("c.ts", 2)])
    );
    assert_eq!(
        edges(&graph),
        [
            ("b.ts", "a.ts", Side::Base, 1),
            ("c.ts", "b.ts", Side::Both, 1)
        ]
    );
    assert_eq!(
        unknown(&graph),
        [("b.ts", 1, Reason::UnresolvedImport, Side::Head)]
    );
    let gone = &node(&graph, "a.ts").symbols[0];
    assert_eq!(
        (gone.change, gone.base_line, gone.head_line),
        (Change::Deleted, Some(1), None)
    );
}

#[test]
fn a_renamed_file_is_one_node() {
    let base = [("a.ts", OLD), ("b.ts", "import './a';")];
    let stale = graph(&base, &[("z.ts", OLD), base[1]], &[]);
    let renamed = node(&stale, "z.ts");
    assert_eq!(
        (renamed.change, renamed.old_path.as_deref()),
        (Change::Renamed, Some("a.ts"))
    );
    assert!(renamed.hunks.is_empty() && renamed.symbols.is_empty());
    assert_eq!(edges(&stale), [("b.ts", "z.ts", Side::Base, 1)]);
    assert_eq!(
        unknown(&stale),
        [("b.ts", 1, Reason::UnresolvedImport, Side::Head)]
    );
    let repaired = graph(&base, &[("z.ts", OLD), ("b.ts", "import './z';")], &[]);
    assert_eq!(edges(&repaired), [("b.ts", "z.ts", Side::Both, 1)]);
    assert!(repaired.unknown.is_empty());

    // Two candidates, another text and empty files are no rename.
    for (old, new) in [
        (vec![("a.ts", OLD)], vec![("y.ts", OLD), ("z.ts", OLD)]),
        (vec![("a.ts", OLD), ("b.ts", OLD)], vec![("z.ts", OLD)]),
        (vec![("a.ts", OLD)], vec![("z.ts", NEW)]),
        (vec![("a.ts", "")], vec![("z.ts", "")]),
    ] {
        let graph = graph(&old, &new, &[]);
        assert_eq!(graph.nodes.len(), old.len() + new.len());
        assert!(
            graph
                .nodes
                .iter()
                .all(|n| n.change != Change::Renamed && n.old_path.is_none())
        );
    }
}

#[test]
fn text_of_files_without_analysis_never_leaves() {
    let secret = "TOKEN=hunter2-";
    let names = [
        ".env",
        ".env.local",
        "app/.env.ts",
        "app/.ENV.js",
        ".env.d/a.ts",
        ".ENV/a.ts",
        "app/.Env.d/b/a.py",
        "Cargo.lock",
        "package.json",
        "types.d.ts",
        "logo.png",
        "notes",
    ];
    for name in names {
        let texts = [format!("{secret}1"), format!("{secret}2")];
        for (base, head) in [
            (Some(&texts[0]), Some(&texts[1])),
            (None, Some(&texts[1])),
            (Some(&texts[0]), None),
        ] {
            let side = |text: Option<&String>| {
                let mut tree = Tree::new();
                if let Some(text) = text {
                    tree.insert(path(name), text.as_bytes());
                }
                tree
            };
            let graph = build(&side(base), &side(head));
            let node = node(&graph, name);
            assert_eq!(node.language, None);
            assert_eq!(node.hunks_state, HunksState::NotShown);
            assert_eq!(node.symbols_state, SymbolsState::NotSupported);
            assert_eq!(node.importers_state, ImportersState::NotDetermined);
            assert!(!to_compact_string(&graph).contains("hunter2"), "{name}");
        }
    }
}

#[test]
fn a_source_file_that_is_only_named_env_is_shown() {
    for name in ["src/env.ts", "env/a.ts", "src/a.env.ts"] {
        let graph = graph(&[(name, OLD)], &[(name, NEW)], &[]);
        assert_eq!(node(&graph, name).hunks.len(), 1, "{name}");
    }
}

#[test]
fn a_changed_style_sheet_has_its_importer() {
    let graph = graph(
        &[("a.css", "a{}")],
        &[("a.css", "b{}")],
        &[("b.ts", "import './a.css';\nimport './gone.css';")],
    );
    assert_eq!(edges(&graph), [("b.ts", "a.css", Side::Both, 1)]);
    assert_eq!(
        unknown(&graph),
        [("b.ts", 2, Reason::UnresolvedImport, Side::Both)]
    );
}

#[test]
fn skipped_entries_are_counted_and_never_silently_unchanged() {
    let link = CapturedPath::from_bytes(b"a.ts");
    let (one, two) = (ContentDigest::of_bytes(b"1"), ContentDigest::of_bytes(b"2"));
    let run = |base: Option<ContentDigest>, head: Option<ContentDigest>| {
        let (mut a, mut b) = (Tree::new(), Tree::new());
        a.skip(link.clone(), SkipReason::Symlink, base);
        b.skip(link.clone(), SkipReason::Symlink, head);
        build(&a, &b)
    };
    let open = [("a.ts", 1, Reason::NotRead, Side::Both)];
    for (base, head) in [(None, None), (Some(one), None), (None, Some(one))] {
        let graph = run(base, head);
        assert_eq!((graph.nodes.len(), graph.counts.files_skipped), (0, 1));
        assert_eq!(unknown(&graph), open);
    }
    let same = run(Some(one), Some(one));
    assert!(same.nodes.is_empty() && same.unknown.is_empty());
    let other = run(Some(one), Some(two));
    assert_eq!(node(&other, "a.ts").hunks_state, HunksState::NotShown);

    // Skipping wins over inserting, in either order, and withholds the text.
    for skip_first in [true, false] {
        let mut head = Tree::new();
        if skip_first {
            head.skip(link.clone(), SkipReason::Symlink, Some(one));
        }
        head.insert(path("a.ts"), NEW.as_bytes());
        head.skip(link.clone(), SkipReason::Symlink, Some(one));
        assert!(head.files().is_empty());
        let graph = build(&tree(&[("a.ts", OLD), ("b.ts", "import './a';")]), &head);
        assert_eq!(node(&graph, "a.ts").change, Change::Modified);
        assert!(node(&graph, "a.ts").hunks.is_empty());
    }
    // An import of a skipped file is not settled.
    let mut both = tree(&[("b.ts", "import './a';")]);
    both.skip(link, SkipReason::Symlink, Some(one));
    assert_eq!(build(&both, &both).counts.imports_unknown, 1);
}

#[test]
fn an_importer_that_cannot_be_read_leaves_a_visible_gap() {
    let sides = |edit: &dyn Fn(&mut Tree)| {
        let (mut base, mut head) = (tree(&[("a.ts", OLD)]), tree(&[("a.ts", NEW)]));
        edit(&mut base);
        edit(&mut head);
        let graph = build(&base, &head);
        assert!(graph.edges.is_empty());
        assert_eq!(hops(&graph), BTreeMap::from([("a.ts", 0)]));
        assert_eq!(graph.counts.files_skipped, 1);
        graph
    };
    let same = Some(ContentDigest::of_bytes(b"same"));
    let link = CapturedPath::from_bytes(b"b.ts");
    let skipped = sides(&|tree| tree.skip(link.clone(), SkipReason::Symlink, same));
    assert!(skipped.unknown.is_empty());

    let large = format!("import './a';{}", " ".repeat(MAX_FILE_BYTES));
    let large = sides(&|tree| tree.insert(path("b.ts"), large.as_bytes()));
    assert_eq!(unknown(&large), [("b.ts", 1, Reason::TooLarge, Side::Both)]);

    let broken = sides(&|tree| tree.insert(path("b.ts"), &b"import './a'; ("[..]));
    assert_eq!(
        unknown(&broken),
        [("b.ts", 1, Reason::ParseError, Side::Both)]
    );
}

#[test]
fn go_files_of_one_package_are_counted() {
    let rest = [
        ("till/b.go", "package till\n"),
        ("till/c.go", "package till\n"),
        ("till/a_test.go", "package till\n"),
        ("till/sub/d.go", "package sub\n"),
        ("till/e.ts", OLD),
    ];
    let changed = ("till/a.go", "package till\n");
    for (base, head) in [(vec![changed], vec![]), (vec![], vec![changed])] {
        let graph = graph(&base, &head, &rest);
        assert_eq!(node(&graph, "till/a.go").same_package, 2);
    }
    let script = graph(&[("till/e.ts", OLD)], &[("till/e.ts", NEW)], &rest[..4]);
    assert_eq!(node(&script, "till/e.ts").same_package, 0);
}

#[test]
fn a_changed_package_initializer_can_have_importers_without_an_edge() {
    use ImportersState::{NotDetermined, Partial, Read};
    let init = "pkg/__init__.py";
    let (old, new) = ("LIMIT = 1\n", "LIMIT = 2\n");
    let rest = [
        ("pkg/a.py", "from . import b\nfrom .b import X\n"),
        ("pkg/b.py", "X = 1\n"),
        ("pkg/sub/c.py", "from .. import b\nfrom ..b import X\n"),
    ];
    for (base, head, id, change, state) in [
        (
            Some((init, old)),
            Some((init, new)),
            init,
            Change::Modified,
            Partial,
        ),
        (None, Some((init, new)), init, Change::Added, Partial),
        (Some((init, old)), None, init, Change::Deleted, Partial),
        (
            Some(("pkg/z.py", old)),
            Some((init, old)),
            init,
            Change::Renamed,
            Partial,
        ),
        (
            Some((init, old)),
            Some(("pkg/z.py", old)),
            "pkg/z.py",
            Change::Renamed,
            Partial,
        ),
        // The state that says less stays.
        (
            Some((init, old)),
            Some(("pkg/z.txt", old)),
            "pkg/z.txt",
            Change::Renamed,
            NotDetermined,
        ),
        (
            Some(("__init__.py", old)),
            Some(("__init__.py", new)),
            "__init__.py",
            Change::Modified,
            Partial,
        ),
        (
            Some(("pkg/y.py", old)),
            Some(("pkg/z.py", old)),
            "pkg/z.py",
            Change::Renamed,
            Read,
        ),
        (
            Some(("pkg/my__init__.py", old)),
            Some(("pkg/my__init__.py", new)),
            "pkg/my__init__.py",
            Change::Modified,
            Read,
        ),
        (
            Some(("__init__.py/z.py", old)),
            Some(("__init__.py/z.py", new)),
            "__init__.py/z.py",
            Change::Modified,
            Read,
        ),
    ] {
        let graph = graph(base.as_slice(), head.as_slice(), &rest);
        let node = node(&graph, id);
        assert_eq!(
            (node.change, node.importers_state),
            (change, state),
            "{base:?} {head:?}"
        );
        assert!(
            graph.edges.is_empty() && graph.unknown.is_empty(),
            "{base:?} {head:?}"
        );
    }
}

#[test]
fn an_unchanged_package_initializer_keeps_its_state() {
    let rest = [("pkg/__init__.py", "from .b import X\n")];
    let graph = graph(
        &[("pkg/b.py", "X = 1\n")],
        &[("pkg/b.py", "X = 2\n")],
        &rest,
    );
    assert_eq!(
        edges(&graph),
        [("pkg/__init__.py", "pkg/b.py", Side::Both, 1)]
    );
    for node in &graph.nodes {
        assert_eq!(node.importers_state, ImportersState::Read, "{}", node.id);
    }
}

#[test]
fn symbols_added_modified_and_deleted() {
    let base = "export class Till {\n  open() { return 1; }\n  shut() {}\n}\n\
        export const pay = async () => 1;\nconst LIMIT = 1;\nfunction gone() {}\n\
        interface A { x: 1 }\nfunction same() {}\n";
    let head = "export class Till {\n  open() { return 2; }\n  shut() {}\n}\n\
        export const pay = async () => 2;\nconst LIMIT = 2;\nfunction fresh() {}\n\
        interface A { x: 2 }\nfunction same() {}\n";
    let graph = graph(&[("a.ts", base)], &[("a.ts", head)], &[]);
    let node = node(&graph, "a.ts");
    let symbols: Vec<_> = node
        .symbols
        .iter()
        .map(|s| (s.name.as_str(), s.kind, s.change, s.base_line, s.head_line))
        .collect();
    assert_eq!(
        symbols,
        [
            ("Till", "class", Change::Modified, Some(1), Some(1)),
            ("Till.open", "method", Change::Modified, Some(2), Some(2)),
            ("pay", "function", Change::Modified, Some(5), Some(5)),
            ("LIMIT", "variable", Change::Modified, Some(6), Some(6)),
            ("gone", "function", Change::Deleted, Some(7), None).min((
                "fresh",
                "function",
                Change::Added,
                None,
                Some(7)
            )),
            ("gone", "function", Change::Deleted, Some(7), None).max((
                "fresh",
                "function",
                Change::Added,
                None,
                Some(7)
            )),
            ("A", "interface", Change::Modified, Some(8), Some(8)),
        ]
    );
    assert_eq!(node.symbols_state, SymbolsState::Read);
}

#[test]
fn a_new_namesake_does_not_mark_the_others() {
    let base = "class A { run() { return 1; } }\nclass B { go() {} }\n";
    let head = "class A { run() { return 1; } }\nclass B { go() {} }\nclass C { run() {} }\n";
    let graph = graph(&[("a.js", base)], &[("a.js", head)], &[]);
    let names: Vec<_> = node(&graph, "a.js")
        .symbols
        .iter()
        .map(|s| (s.name.as_str(), s.change))
        .collect();
    assert_eq!(names, [("C", Change::Added), ("C.run", Change::Added)]);
}

/// The lines of every changed declaration: name, base and head, each first and last.
type Lines = (String, Option<(u32, u32)>, Option<(u32, u32)>);

fn lines(name: &str, base: &str, head: &str) -> Vec<Lines> {
    let graph = graph(&[(name, base)], &[(name, head)], &[]);
    let node = node(&graph, name);
    assert_eq!(node.symbols_state, SymbolsState::Read, "{name}");
    let both = |first: Option<u32>, last: Option<u32>| {
        // A side has both lines or none.
        assert_eq!(first.is_some(), last.is_some(), "{name}");
        first.zip(last)
    };
    node.symbols
        .iter()
        .map(|s| {
            let base = both(s.base_line, s.base_end_line);
            (s.name.clone(), base, both(s.head_line, s.head_end_line))
        })
        .collect()
}

/// A function in each grammar, from line 2 to line 5, with blank lines behind it.
const FUNCTIONS: [(&str, &str); 19] = [
    (
        "a.sh",
        "\npay() {\n  drop\n  keep\n}\n\n\nrest() {\n  keep\n}\n",
    ),
    (
        "a.c",
        "\nint pay() {\n  drop();\n  return 1;\n}\n\n\nint rest() { return 1; }\n",
    ),
    (
        "a.cpp",
        "\nint pay() {\n  drop();\n  return 1;\n}\n\n\nint rest() { return 1; }\n",
    ),
    (
        "a.cs",
        "class Till {\n  int pay() {\n    drop();\n    return 1;\n  }\n\n\n  int rest() { return 1; }\n}\n",
    ),
    (
        "a.dart",
        "\nint pay() {\n  drop();\n  return 1;\n}\n\n\nint rest() { return 1; }\n",
    ),
    (
        "a.ex",
        "defmodule Till do\n  def pay do\n    drop()\n    1\n  end\n\n\n  def rest do\n    1\n  end\nend\n",
    ),
    (
        "a.go",
        "package a\nfunc pay() int {\n\tdrop()\n\treturn 1\n}\n\n\nfunc rest() int { return 1 }\n",
    ),
    (
        "a.java",
        "class Till {\n  int pay() {\n    drop();\n    return 1;\n  }\n\n\n  int rest() { return 1; }\n}\n",
    ),
    (
        "a.js",
        "\nfunction pay() {\n  drop();\n  return 1;\n}\n\n\nfunction rest() {}\n",
    ),
    (
        "a.kt",
        "\nfun pay(): Int {\n  drop()\n  return 1\n}\n\n\nfun rest(): Int { return 1 }\n",
    ),
    (
        "a.lua",
        "\nfunction pay()\n  drop()\n  return 1\nend\n\n\nfunction rest() end\n",
    ),
    (
        "a.php",
        "<?php\nfunction pay() {\n  drop();\n  return 1;\n}\n\n\nfunction rest() {}\n",
    ),
    (
        "a.py",
        "\ndef pay():\n    drop()\n    keep()\n    return 1\n\n\ndef rest():\n    pass\n",
    ),
    ("a.rb", "\ndef pay\n  drop\n  1\nend\n\n\ndef rest\nend\n"),
    (
        "a.rs",
        "\nfn pay() -> u8 {\n    drop();\n    1\n}\n\n\nfn rest() {}\n",
    ),
    (
        "a.scala",
        "object Till {\n  def pay(): Int = {\n    drop()\n    1\n  }\n\n\n  def rest(): Int = 1\n}\n",
    ),
    (
        "a.swift",
        "\nfunc pay() -> Int {\n  drop()\n  return 1\n}\n\n\nfunc rest() -> Int { return 1 }\n",
    ),
    (
        "a.ts",
        "\nexport async function pay(): Promise<number> {\n  drop();\n  return 1;\n}\n\n\nfunction rest() {}\n",
    ),
    (
        "a.tsx",
        "\nexport const Pay = () => {\n  drop();\n  return <p>1</p>;\n};\n\n\nfunction rest() {}\n",
    ),
];

#[test]
fn a_changed_function_ends_at_its_last_line_in_every_grammar() {
    let mut grammars = Vec::new();
    for (name, base) in FUNCTIONS {
        let head: String = base
            .split_inclusive('\n')
            .filter(|line| !line.contains("drop"))
            .collect();
        let found = lines(name, base, &head);
        let pay: Vec<_> = found
            .iter()
            .filter(|(name, ..)| name.to_lowercase().ends_with("pay"))
            .map(|(_, base, head)| (*base, *head))
            .collect();
        assert_eq!(pay, [(Some((2, 5)), Some((2, 4)))], "{name} {found:?}");
        assert!(
            !found.iter().any(|(name, ..)| name.ends_with("rest")),
            "{name}"
        );
        grammars.push(analyzed(name));
    }
    grammars.sort_unstable();
    let mut all: Vec<_> = REGISTRY.iter().map(|grammar| grammar.id()).collect();
    all.sort_unstable();
    assert_eq!(grammars, all);
}

fn analyzed(name: &str) -> &'static str {
    match classify(&path(name)) {
        SourceKind::Grammar(grammar) => grammar.id(),
        other => panic!("{name} {other:?}"),
    }
}

#[test]
fn the_last_line_of_a_declaration_belongs_to_its_side() {
    let one = |name: &str, base, head| vec![(name.to_owned(), base, head)];
    // The demo of a removed check.
    let base = "import { requireAdmin } from \"./auth\";\nimport { db } from \"./db\";\n\
        export async function refundOrder(user, id) {\n  requireAdmin(user);\n\
        \x20 await db.refunds.insert({ id });\n}\n";
    let head = base.replace("  requireAdmin(user);\n", "");
    let refund = one("refundOrder", Some((3, 6)), Some((3, 5)));
    assert_eq!(lines("a.ts", base, &head), refund);
    let windows = |text: &str| text.replace('\n', "\r\n");
    assert_eq!(lines("a.ts", &windows(base), &windows(&head)), refund);
    // Without a final line break, and with letters of several bytes in front.
    assert_eq!(lines("a.ts", base.trim_end(), head.trim_end()), refund);
    let wide = |text: &str| text.replace("./auth", "./\u{e4}\u{1f512}");
    assert_eq!(lines("a.ts", &wide(base), &wide(&head)), refund);
    // On one line, and on one side only.
    assert_eq!(
        lines("a.ts", OLD, NEW),
        one("pay", Some((1, 1)), Some((1, 1)))
    );
    let long = "function pay() {\n  return 1;\n}\n";
    assert_eq!(lines("a.ts", "", long), one("pay", None, Some((1, 3))));
    assert_eq!(lines("a.ts", long, ""), one("pay", Some((1, 3)), None));
    // The first line is the one of the name, also below a decorator.
    let base = "@guard\nclass Till:\n    @check\n    def pay(self):\n        a()\n        b()\n\n    x = 1\n\n\n";
    let head = base.replace("        a()\n", "");
    assert_eq!(
        lines("a.py", base, &head),
        [
            ("Till".to_owned(), Some((2, 8)), Some((2, 7))),
            ("Till.pay".to_owned(), Some((4, 6)), Some((4, 5))),
        ]
    );
    // Without braces the node of a Scala body also holds the blank lines behind it.
    let base =
        "object Till:\n  def pay(): Int =\n    drop()\n    1\n\n\n  def rest(): Int =\n    2\n\n\n";
    let head = base.replace("    drop()\n", "");
    assert_eq!(
        lines("a.scala", base, &head),
        [
            ("Till".to_owned(), Some((1, 8)), Some((1, 7))),
            ("Till.pay".to_owned(), Some((2, 4)), Some((2, 3))),
        ]
    );
}

type Row = (&'static str, &'static str, &'static str, &'static str);

/// Each row changes the one symbol that it names.
fn changed_symbols(rows: &[Row]) -> Vec<Graph> {
    rows.iter()
        .map(|&(name, old, new, symbol)| {
            let graph = graph(&[(name, old)], &[(name, new)], &[]);
            let node = node(&graph, name);
            assert!(
                node.symbols
                    .iter()
                    .any(|s| s.name == symbol && s.change == Change::Modified),
                "{:?}",
                node.symbols
            );
            assert_eq!(node.hunks.len(), 1);
            graph
        })
        .collect()
}

#[test]
fn go_and_rust_have_hunks_and_symbols() {
    changed_symbols(&[
        (
            "a.go",
            "package a\n\nfunc Pay() int { return 1 }\n",
            "package a\n\nfunc Pay() int { return 2 }\n",
            "Pay",
        ),
        (
            "a.rs",
            "impl Till {\n    fn pay() -> u8 { 1 }\n}\n",
            "impl Till {\n    fn pay() -> u8 { 2 }\n}\n",
            "Till::pay",
        ),
    ]);
}

#[test]
fn languages_without_a_reader_say_that_importers_are_not_determined() {
    for graph in changed_symbols(&[
        (
            "A.java",
            "class Till {\n  int pay() { return 1; }\n}\n",
            "class Till {\n  int pay() { return 2; }\n}\n",
            "Till.pay",
        ),
        ("a.rb", "def pay\n  1\nend\n", "def pay\n  2\nend\n", "pay"),
    ]) {
        let node = &graph.nodes[0];
        assert_eq!(node.importers_state, ImportersState::NotDetermined);
        assert_eq!(graph.counts.files_imports_not_read, 1);
        let id = node.language.unwrap();
        assert!(!graph.counts.blast_radius_languages.contains(&id));
    }
}

#[test]
fn a_parse_error_keeps_the_hunks() {
    for name in ["a.ts", "a.go"] {
        let graph = graph(&[(name, "x\n")], &[(name, "func ( {\n")], &[]);
        let node = node(&graph, name);
        assert_eq!(node.symbols_state, SymbolsState::ParseError);
        assert!(node.symbols.is_empty());
        assert_eq!(
            (node.hunks.len(), node.hunks_state),
            (1, HunksState::Complete)
        );
        assert!(graph.unknown.iter().any(|u| u.reason == Reason::ParseError));
    }
}

#[test]
fn hunks_follow_the_bytes_of_the_lines() {
    let lines = |base: &str, head: &str| {
        let graph = graph(&[("a.go", base)], &[("a.go", head)], &[]);
        node(&graph, "a.go").hunks[0].clone()
    };
    let hunk = lines(
        "1\n2\n3\n4\n5\n6\n7\n8\n9\n",
        "1\n2\n3\n4\nfive\n6\n7\n8\n9\n",
    );
    assert_eq!(
        hunk.lines,
        [" 2", " 3", " 4", "-5", "+five", " 6", " 7", " 8"]
    );
    assert_eq!(
        (
            hunk.base_start,
            hunk.base_lines,
            hunk.head_start,
            hunk.head_lines
        ),
        (2, 7, 2, 7)
    );
    assert_eq!(lines("a\n", "a\r\n").lines, ["-a", "+a\r"]);
    assert_eq!(
        lines("a\n", "a").lines,
        ["-a", "+a", "\\ No newline at end of file"]
    );
    let added = lines("", "a\n");
    assert_eq!(
        (added.base_start, added.base_lines, added.head_start),
        (0, 0, 1)
    );
}

#[test]
fn bytes_that_are_not_text() {
    for bytes in [&b"a\0b"[..], &[0xff, 0xfe]] {
        let mut head = Tree::new();
        head.insert(path("a.ts"), bytes);
        let graph = build(&tree(&[("a.ts", OLD)]), &head);
        let node = node(&graph, "a.ts");
        assert_eq!(node.hunks_state, HunksState::Binary);
        assert!(node.hunks.is_empty());
        assert!(graph.unknown.iter().any(|u| u.reason == Reason::ParseError));
    }
}

#[test]
fn each_limit_is_named() {
    let long = "x()\n".repeat(MAX_HUNK_LINES + 1);
    let cut = graph(&[], &[("a.py", &long)], &[]);
    let hunk = &node(&cut, "a.py").hunks[0];
    assert_eq!(node(&cut, "a.py").hunks_state, HunksState::Cut);
    assert_eq!(
        (hunk.lines.len(), hunk.head_lines as usize),
        (MAX_HUNK_LINES, MAX_HUNK_LINES)
    );

    for name in ["a.ts", "a.go"] {
        let large = "/".repeat(MAX_FILE_BYTES + 1);
        let graph = graph(&[], &[(name, &large)], &[]);
        assert_eq!(node(&graph, name).hunks_state, HunksState::Cut);
        assert_eq!(unknown(&graph), [(name, 1, Reason::TooLarge, Side::Head)]);
    }

    let mut head = Tree::new();
    for i in 0..=MAX_CHANGED_FILES {
        head.insert(path(&format!("{i:05}.txt")), format!("{i}").into_bytes());
    }
    let graph = build(&Tree::new(), &head);
    assert_eq!(graph.nodes.len(), MAX_CHANGED_FILES);
    assert_eq!(graph.counts.files_changed as usize, MAX_CHANGED_FILES + 1);
    assert_eq!(
        unknown(&graph),
        [("02000.txt", 1, Reason::Limit, Side::Head)]
    );
}

#[test]
fn equal_sides_are_empty_and_order_does_not_matter() {
    let base = [
        ("a.ts", OLD),
        ("b.ts", "import './a';"),
        ("c.go", "package c\n"),
        (".env", "A=1"),
    ];
    let head = [
        ("a.ts", NEW),
        base[1],
        ("c.go", "package d\n"),
        (".env", "A=2"),
    ];
    let same = build(&tree(&base), &tree(&base));
    assert!(same.nodes.is_empty() && same.edges.is_empty());

    let expected = to_compact_string(&build(&tree(&base), &tree(&head)));
    let reversed = |files: Files<'_>| tree(&files.iter().rev().copied().collect::<Vec<_>>());
    for _ in 0..5 {
        let again = to_compact_string(&build(&reversed(&base), &reversed(&head)));
        assert_eq!(again, expected);
    }
    // Shared bytes are only faster.
    let shared: Arc<[u8]> = Arc::from("import './a';".as_bytes());
    let (mut a, mut b) = (tree(&base), tree(&head));
    a.insert(path("b.ts"), shared.clone());
    b.insert(path("b.ts"), shared);
    assert_eq!(to_compact_string(&build(&a, &b)), expected);
}

#[test]
fn aliases_do_not_change_the_resolver() {
    use std::collections::BTreeSet;
    use veryn_core::snapshot::{FileEntry, Language, PolicySource, Snapshot};
    use veryn_lang::resolve::{Failure, Request, Resolver};

    let files = ["src/a.ts", "b.ts"].map(|p| (path(p), FileEntry::new("", Language::TypeScript)));
    let snapshot = Snapshot::new(
        BTreeMap::from(files),
        BTreeMap::new(),
        BTreeSet::new(),
        PolicySource::new(path("policy.toml"), ""),
    );
    let found = Resolver::new(&snapshot).resolve(&path("b.ts"), Request::Script("@/a"));
    assert_eq!(found.target, Err(Failure::BareSpecifier));
}

#[test]
fn a_passed_deadline_still_gives_a_graph_that_names_every_gap() {
    let base = tree(&[
        ("a.ts", OLD),
        ("a.go", "package a\n"),
        ("b.ts", "import './a';"),
    ]);
    let head = tree(&[
        ("a.ts", NEW),
        ("a.go", "package b\n"),
        ("b.ts", "import './a';"),
    ]);
    let (graph, late) = build_until(&base, &head, Some(Instant::now()));
    assert!(late);
    assert_eq!(hops(&graph), BTreeMap::from([("a.go", 0), ("a.ts", 0)]));
    // Nothing is started after the end, so there is not even a diff.
    for node in &graph.nodes {
        assert_eq!(node.hunks_state, HunksState::NotShown);
    }
    assert_eq!((graph.counts.files_scanned, graph.edges.len()), (0, 0));
    assert_eq!(
        unknown(&graph),
        ["a.go", "a.ts", "b.ts"].map(|path| (path, 1, Reason::Limit, Side::Both))
    );
}

#[test]
fn the_end_of_the_run_stops_a_parse_and_is_told_apart_from_the_limit_of_a_file() {
    let code = calls(40_000);
    let unchanged = [("a.py", "A = 1\n"), ("b.py", &code)];
    // Nothing reads the imports of this language, so only its symbols need a parse.
    let c = code.replace("import a\n", "").replace(')', ");");
    let added = format!("{c}f(2);\n");
    for (base, head, files) in [
        (
            &unchanged[..],
            &[("a.py", "A = 2\n"), ("b.py", &code)][..],
            &["a.py", "b.py"][..],
        ),
        (&[("c.c", &c)], &[("c.c", &added)], &["c.c"]),
    ] {
        let (base, head) = (tree(base), tree(head));
        // The parse needs much longer. If the time is over before it, the answer is the same.
        let soon = Instant::now().checked_add(Duration::from_millis(20));
        let (graph, late) = build_until(&base, &head, soon);
        assert!(late, "{files:?}");
        assert!(graph.edges.is_empty());
        let limit: Vec<_> = files
            .iter()
            .map(|file| (*file, 1, Reason::Limit, Side::Both))
            .collect();
        assert_eq!(unknown(&graph), limit);
        for node in &graph.nodes {
            assert_eq!(node.symbols_state, SymbolsState::NotSupported);
        }
        assert!(!build_until(&base, &head, None).1, "{files:?}");
    }
    // The limit of a file is not the end of the run.
    let deep = comments_in_a_block(10_000);
    let later = Instant::now().checked_add(Duration::from_secs(3_600));
    let (graph, late) = build_until(&tree(&[]), &tree(&[("b.py", &deep)]), later);
    assert_eq!(unknown(&graph), [("b.py", 1, Reason::Limit, Side::Head)]);
    assert!(!late);
}

#[test]
fn hostile_files_of_every_kind_give_a_graph() {
    let deep = |open: &str| open.repeat(100_000).into_bytes();
    let texts = [
        vec![],
        vec![0xff; 300],
        b"\xef\xbb\xbf\r\r\n\0".to_vec(),
        "\u{202e}\u{1f600}é".repeat(500).into_bytes(),
        deep("("),
        deep("{\"extends\":["),
        deep("a?b:"),
        deep("import '"),
        deep("<a>"),
        deep("!"),
    ];
    let kinds = [
        "sh", "c", "h", "cpp", "cs", "dart", "ex", "go", "java", "js", "jsx", "kt", "lua", "php",
        "py", "rb", "rs", "scala", "swift", "ts", "tsx", "mts", "d.ts", "json", "mod", "toml",
    ];
    let names = [
        "tsconfig.json",
        "package.json",
        "go.mod",
        "Cargo.toml",
        "x/__init__.py",
    ];
    let names: Vec<_> = kinds
        .iter()
        .map(|kind| format!("a.{kind}"))
        .chain(names.map(str::to_owned))
        .collect();
    let empty = Tree::new();
    // The assertions hold wherever a parse ends, so the deadline only keeps the test short.
    let check = |names: &[String], text: &Arc<[u8]>, time: u64| {
        let mut head = Tree::new();
        for name in names {
            head.insert(path(name), text.clone());
        }
        for (base, head) in [(&empty, &head), (&head, &empty)] {
            let end = Instant::now().checked_add(Duration::from_millis(time));
            let (graph, late) = build_until(base, head, end);
            assert_eq!(graph.nodes.len(), names.len());
            assert_eq!(graph.counts.files_changed as usize, names.len());
            // Work that the deadline stopped is always named.
            assert!(!late || !graph.unknown.is_empty());
        }
    };
    for text in texts {
        let text: Arc<[u8]> = text.into();
        // Together, so that every kind stands beside the files that say where imports lead.
        check(&names, &text, 1_000);
        // And alone, so that a slow file cannot use up the time of the others.
        std::thread::scope(|scope| {
            for names in names.chunks(8) {
                let (check, text) = (&check, &text);
                scope.spawn(move || {
                    for name in names {
                        check(std::slice::from_ref(name), text, 200);
                    }
                });
            }
        });
    }
}

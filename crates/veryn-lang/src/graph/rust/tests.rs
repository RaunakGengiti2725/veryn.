use super::*;
use crate::universal::{self, Grammar};

fn module(source: &str) -> Option<Module> {
    let tree = universal::parse(Grammar::Rust, source.as_bytes()).ok()?;
    (!tree.root_node().has_error()).then(|| read(tree.root_node(), source))
}

/// Every import of one file: the targets, `+` before a passage, `?` before a reason.
fn all(files: &[(&str, &str)], importer: &str) -> Vec<String> {
    let modules: Vec<_> = files
        .iter()
        .filter(|(p, _)| p.ends_with(".rs"))
        .map(|(p, s)| (*p, module(s)))
        .collect();
    let index = Index::new(
        modules.iter().map(|(p, m)| (*p, m.as_ref())),
        files.iter().filter(|(p, _)| p.ends_with(".toml")).copied(),
    );
    let this = modules.iter().find(|(p, _)| *p == importer).unwrap();
    let imports = &this.1.as_ref().unwrap().imports;
    imports
        .iter()
        .map(|i| {
            let found = index.resolve(importer, i);
            let targets = found.targets.into_iter();
            targets
                .chain(found.passages.into_iter().map(|p| format!("+{p}")))
                .chain(found.unknown.into_iter().map(|r| format!("?{r:?}")))
                .chain(found.external.then(|| "outside".to_owned()))
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect()
}

const TOML: (&str, &str) = (
    "Cargo.toml",
    "[package]\nname = \"my-app\"\nedition = \"2024\"\n",
);

/// One line at the end of `src/x.rs` in a small crate.
fn one(line: &str) -> String {
    let files = [
        TOML,
        (
            "src/lib.rs",
            "mod a;\nmod x;\npub use a::deep::Thing;\npub use a::deep as short;\npub struct Top;\n",
        ),
        (
            "src/a.rs",
            "pub mod deep;\npub fn f() {}\npub enum E { A }\npub mod inline { pub struct I; }\n",
        ),
        ("src/a/deep.rs", "pub struct Thing;\npub fn g() {}\n"),
        ("src/x.rs", line),
        ("tests/t.rs", line),
    ];
    all(&files, "src/x.rs").join(" | ")
}

#[test]
fn paths_lead_to_the_deepest_module() {
    for (line, want) in [
        ("use crate::a::f;", "src/a.rs"),
        ("use crate::a;", "src/a.rs"),
        ("use super::a::deep::Thing as T;", "src/a/deep.rs"),
        (
            "use crate::a::deep::{self, Thing};",
            "src/a/deep.rs | src/a/deep.rs",
        ),
        ("use crate::a::{f, deep::g};", "src/a.rs | src/a/deep.rs"),
        ("use crate::a::deep::*;", "src/a/deep.rs"),
        ("use crate::a::E::A;", "src/a.rs"),
        ("use crate::a::inline::I;", "src/a.rs"),
        ("use crate::Top;", "src/lib.rs"),
        ("fn h() { crate::a::f(); }", "src/a.rs"),
        (
            "fn h() -> crate::a::deep::Thing { todo!() }",
            "src/a/deep.rs",
        ),
        (
            "fn h() { let _ = crate::a::deep::Thing::<u8>::new(); }",
            "src/a/deep.rs",
        ),
        ("fn h() { assert_eq!(1, crate::a::f(2)); }", "src/a.rs"),
        ("macro_rules! m { () => { $crate::a::f() } }", "src/a.rs"),
        (
            "fn h() { use crate::a::deep as d; d::g(); }",
            "src/a/deep.rs | src/a/deep.rs",
        ),
        (
            "use crate::a::deep;\nfn h() { deep::g(); }",
            "src/a/deep.rs | src/a/deep.rs",
        ),
        ("use super::*;\nfn h() { a::f(); }", "src/lib.rs | src/a.rs"),
        ("mod inner { use super::super::a::f; }", "src/a.rs"),
    ] {
        assert_eq!(one(line), want, "{line}");
    }
}

#[test]
fn a_forwarded_name_leads_to_the_file_that_was_named() {
    // The item is taken from lib.rs, its own import shows the way on.
    assert_eq!(one("use crate::Thing;"), "src/lib.rs");
    // A forwarded module is entered, lib.rs is passed.
    assert_eq!(one("use crate::short::g;"), "src/a/deep.rs +src/lib.rs");
}

#[test]
fn what_does_not_exist_is_unknown() {
    for line in [
        "use crate::gone::X;",
        "use crate::a::gone;",
        "use super::super::a;",
        "use gone::X;",
        "fn h() { crate::gone::f(); }",
        "mod gone;",
    ] {
        assert_eq!(one(line), "?Missing", "{line}");
    }
}

#[test]
fn outside_and_plain_paths_are_neither_edge_nor_unknown() {
    assert_eq!(one("use std::fmt;"), "outside");
    assert_eq!(one("use undeclared::X;"), "?Missing");
    for line in [
        "fn h() { let _ = u32::MAX; }",
        "fn h() { Vec::<u8>::new(); }",
        "fn h() { println!(\"{}\", a::b); }",
        "fn h() -> Option<u8> { Self::x }",
    ] {
        assert_eq!(one(line).replace(" | ", ""), "", "{line}");
    }
    assert_eq!(
        module("// use crate::a;\nconst S: &str = \"use crate::a;\";")
            .unwrap()
            .imports,
        []
    );
}

#[test]
fn mod_items_are_passages_and_follow_their_folders() {
    let files = [
        TOML,
        (
            "src/lib.rs",
            "mod a;\nmod b;\nmod out { mod c; }\n#[path = \"else/where.rs\"]\nmod d;\n#[cfg_attr(unix, path = \"u.rs\")]\nmod e;\nmod two;\n",
        ),
        ("src/a.rs", "mod n;"),
        ("src/a/n.rs", ""),
        ("src/b/mod.rs", "mod n;"),
        ("src/b/n.rs", ""),
        ("src/out/c.rs", "use crate::two::X;"),
        ("src/else/where.rs", ""),
        ("src/e.rs", ""),
        ("src/two.rs", ""),
        ("src/two/mod.rs", ""),
    ];
    assert_eq!(
        all(&files, "src/lib.rs"),
        [
            "+src/a.rs",
            "+src/b/mod.rs",
            "+src/out/c.rs",
            "+src/else/where.rs",
            "?Missing",
            "+src/two.rs +src/two/mod.rs",
        ]
    );
    assert_eq!(all(&files, "src/a.rs"), ["+src/a/n.rs"]);
    assert_eq!(all(&files, "src/b/mod.rs"), ["+src/b/n.rs"]);
    // Both files of `two` are there: no edge.
    assert_eq!(all(&files, "src/out/c.rs"), ["?Ambiguous"]);
}

#[test]
fn crates_of_a_workspace() {
    let files = [
        (
            "Cargo.toml",
            "[workspace]\nmembers = [\"crates/*\"]\n[workspace.dependencies]\nmy-core = { path = \"crates/core\" } # here\nserde = \"1\"\n",
        ),
        ("crates/core/Cargo.toml", "[package]\nname = \"my-core\"\n"),
        ("crates/core/src/lib.rs", "pub mod id;\npub struct Root;"),
        ("crates/core/src/id.rs", "pub struct Id;"),
        (
            "crates/app/Cargo.toml",
            "[package]\nname = \"app\"\n[dependencies]\nmy-core.workspace = true\nserde = { workspace = true }\n\
            [dependencies.other]\npath = \"../core\"\n[dev-dependencies]\nlog = \"0.4\"\ngone = { path = \"../gone\" }\n",
        ),
        (
            "crates/app/src/main.rs",
            "use my_core::id::Id;\nuse my_core::Root;\nuse other::id;\nuse serde::Serialize;\nuse log::info;\nuse gone::X;\nuse unnamed::X;\nfn f() { my_core::id::f(); ::my_core::id::f(); }\n",
        ),
    ];
    assert_eq!(
        all(&files, "crates/app/src/main.rs"),
        [
            "crates/core/src/id.rs",
            "crates/core/src/lib.rs",
            "crates/core/src/id.rs",
            "outside",
            "outside",
            "?Missing",
            "?Missing",
            "?Missing",
            "?Missing",
        ]
    );
}

/// A crate `foo` in the project, and one import of a dependency.
fn beside(root: &str, dependency: &str, import: &str) -> String {
    let app = format!("[package]\nname = \"app\"\n[dependencies]\n{dependency}\n");
    let files = [
        ("Cargo.toml", root),
        ("foo-bar/Cargo.toml", "[package]\nname = \"foo-bar\"\n"),
        ("foo-bar/src/lib.rs", "pub struct X;"),
        ("app/Cargo.toml", app.as_str()),
        ("app/src/main.rs", import),
    ];
    all(&files, "app/src/main.rs").join(" | ")
}

#[test]
fn a_version_of_a_crate_that_the_project_holds_is_not_outside() {
    let members = "[workspace]\nmembers = [\"app\", \"foo-bar\"]\n";
    let patch = format!("{members}[patch.crates-io]\nfoo-bar = {{ path = \"foo-bar\" }}\n");
    let shared = |entry: &str| format!("{members}[workspace.dependencies]\n{entry}\n");
    let (ambiguous, outside, edge) = ("?Ambiguous", "outside", "foo-bar/src/lib.rs");
    let used = "use foo_bar::X;";
    for (root, dependency, import, want) in [
        (patch.as_str(), "foo-bar = \"1\"", used, ambiguous),
        (members, "foo-bar = \"1\"", used, ambiguous),
        (members, "foo_bar = \"1\"", used, ambiguous),
        (
            members,
            "foo-bar = \"1\"",
            "fn f() { foo_bar::f(); }",
            ambiguous,
        ),
        (
            members,
            "foo-bar = { git = \"https://example.com/foo\" }",
            used,
            ambiguous,
        ),
        (
            members,
            "other = { version = \"1\", package = \"foo-bar\" }",
            "use other::X;",
            ambiguous,
        ),
        (
            &shared("foo-bar = \"1\""),
            "foo-bar.workspace = true",
            used,
            ambiguous,
        ),
        (
            &shared("other = { version = \"1\", package = \"foo-bar\" }"),
            "other = { workspace = true }",
            "use other::X;",
            ambiguous,
        ),
        // The name of the package decides, not the name in the code.
        (
            members,
            "foo-bar = { version = \"1\", package = \"else\" }",
            used,
            outside,
        ),
        (patch.as_str(), "serde = \"1\"", "use serde::X;", outside),
        // A path says which one is meant.
        (
            members,
            "foo-bar = { version = \"1\", path = \"../foo-bar\" }",
            used,
            edge,
        ),
        (
            &shared("foo-bar = { path = \"foo-bar\" }"),
            "foo-bar.workspace = true",
            used,
            edge,
        ),
    ] {
        assert_eq!(beside(root, dependency, import), want, "{dependency}");
    }
}

#[test]
fn tests_and_programs_use_the_library_of_their_package() {
    let files = [
        (
            "Cargo.toml",
            "[package]\nname = \"my-app\"\n[[bin]]\nname = \"b\"\npath = \"tools/b.rs\"\n",
        ),
        ("src/lib.rs", "pub mod a;"),
        ("src/a.rs", "pub fn f() {}"),
        (
            "tests/t.rs",
            "mod common;\nuse my_app::a::f;\nuse common::help;",
        ),
        ("tests/common/mod.rs", "use my_app::a;\npub fn help() {}"),
        ("tools/b.rs", "use my_app::a::f;"),
        ("examples/e/main.rs", "use my_app::a::f;"),
    ];
    assert_eq!(
        all(&files, "tests/t.rs"),
        ["+tests/common/mod.rs", "src/a.rs", "tests/common/mod.rs"]
    );
    for file in ["tests/common/mod.rs", "tools/b.rs", "examples/e/main.rs"] {
        assert_eq!(all(&files, file), ["src/a.rs"], "{file}");
    }
}

#[test]
fn macros_and_includes() {
    let files = [
        TOML,
        ("src/lib.rs", "#[macro_use]\nmod m;\nmod x;\nmod open;"),
        ("src/m.rs", "#[macro_export]\nmacro_rules! mac { () => {} }"),
        ("src/open.rs", "make_items!(A, B);"),
        ("src/gen.rs", ""),
        (
            "src/x.rs",
            "use crate::mac;\nuse crate::open::A;\ninclude!(\"gen.rs\");\ninclude!(concat!(env!(\"OUT_DIR\"), \"/x.rs\"));\nplatform! { mod unix; }",
        ),
    ];
    assert_eq!(
        all(&files, "src/x.rs"),
        [
            "src/m.rs",
            "src/open.rs",
            "src/gen.rs",
            "?Dynamic",
            "?Dynamic"
        ]
    );
}

#[test]
fn a_file_no_crate_reaches_is_not_guessed() {
    let files = [
        TOML,
        ("src/lib.rs", "pub mod a;"),
        ("src/a.rs", ""),
        (
            "src/loose.rs",
            "use crate::a;\nuse super::a;\nuse my_app::a;",
        ),
        ("other/alone.rs", "mod part;\nuse crate::part::X;"),
        ("other/part.rs", "pub struct X;"),
    ];
    assert_eq!(
        all(&files, "src/loose.rs"),
        ["?Missing", "?Missing", "src/a.rs"]
    );
    // Without any package a file is its own crate.
    assert_eq!(
        all(&files[4..], "other/alone.rs"),
        ["+other/part.rs", "other/part.rs"]
    );
}

#[test]
fn circles_end() {
    let files = [
        TOML,
        ("src/lib.rs", "mod a;\nmod b;\npub use a::*;\npub use b::*;"),
        (
            "src/a.rs",
            "pub use crate::b::*;\npub use crate::b::x as y;\nuse crate::q;\n#[path = \"a.rs\"]\nmod again;",
        ),
        (
            "src/b.rs",
            "pub use crate::a::*;\npub use crate::a::y as x;",
        ),
    ];
    for file in ["src/lib.rs", "src/a.rs", "src/b.rs"] {
        assert!(!all(&files, file).is_empty());
    }
}

#[test]
fn a_file_with_a_syntax_error_is_not_read_but_exists() {
    assert_eq!(module("fn ("), None);
    let files = [
        TOML,
        ("src/lib.rs", "mod bad;\nmod x;"),
        ("src/bad.rs", "fn ("),
        ("src/x.rs", "use crate::bad::f;"),
    ];
    assert_eq!(all(&files, "src/x.rs"), ["src/bad.rs"]);
}

#[test]
fn a_name_forwarded_through_many_modules_is_found() {
    let names: Vec<_> = (0..30).map(|i| format!("src/m{i}.rs")).collect();
    let mut sources: Vec<_> = (1..30)
        .map(|i| format!("use super::m{i}::Deep;\npub use crate::m{i}::*;"))
        .collect();
    sources.push("pub enum Deep { A }".to_owned());
    let lib = (0..30).map(|i| format!("mod m{i};\n")).collect::<String>() + "mod x;";
    let mut files = vec![
        TOML,
        ("src/lib.rs", lib.as_str()),
        (
            "src/x.rs",
            "use crate::m0::Deep;\nuse Deep::*;\nfn f() { Deep::A; Deep::A; }",
        ),
    ];
    files.extend(
        names
            .iter()
            .zip(&sources)
            .map(|(n, s)| (n.as_str(), s.as_str())),
    );
    // Taken from m0, whatever stands behind. The repeated path counts once.
    assert_eq!(all(&files, "src/x.rs"), ["src/m0.rs", "", ""]);
}

#[test]
fn globs_that_multiply_end_as_unknown() {
    let names: Vec<_> = (0..14).map(|i| format!("src/m{i}.rs")).collect();
    let every: String = (0..14)
        .map(|i| format!("pub use crate::m{i}::*;\n"))
        .collect();
    let lib = (0..14)
        .map(|i| format!("pub mod m{i};\n"))
        .collect::<String>()
        + "mod x;";
    let mut files = vec![
        TOML,
        ("src/lib.rs", lib.as_str()),
        ("src/x.rs", "use crate::m0::Nowhere;"),
    ];
    files.extend(names.iter().map(|n| (n.as_str(), every.as_str())));
    assert_eq!(all(&files, "src/x.rs"), ["?Ambiguous"]);
}

/// The callers' threads can have small stacks, and no input may hang.
fn small<T: Send + 'static>(run: impl FnOnce() -> T + Send + 'static) -> T {
    let start = std::time::Instant::now();
    let thread = std::thread::Builder::new().stack_size(512 * 1024);
    let out = thread.spawn(run).unwrap().join().unwrap();
    assert!(start.elapsed().as_secs() < 60, "{:?}", start.elapsed());
    out
}

/// `count` files that each hold the lines `line` makes for them, and one import.
fn many(count: usize, import: &str, line: impl Fn(usize) -> String) -> String {
    let mut files = vec![
        ("Cargo.toml".to_owned(), TOML.1.to_owned()),
        ("src/x.rs".to_owned(), import.to_owned()),
    ];
    let mods: String = (0..count).map(|i| format!("pub mod m{i};\n")).collect();
    files.push(("src/lib.rs".to_owned(), format!("mod x;\n{mods}")));
    files.extend((0..count).map(|i| (format!("src/m{i}.rs"), line(i))));
    small(move || {
        let files: Vec<_> = files
            .iter()
            .map(|(p, s)| (p.as_str(), s.as_str()))
            .collect();
        all(&files, "src/x.rs").join(" | ")
    })
}

#[test]
fn circles_of_globs_end_on_a_small_stack() {
    let next = |i: usize| format!("pub use crate::m{}::*;", (i + 1) % 300);
    // Too deep to follow to the end: unknown, not a guess and not a crash.
    assert_eq!(many(300, "use crate::m0::Nowhere;", next), "?Ambiguous");
    let two = |i: usize| format!("pub use crate::m{}::*;", 1 - i);
    assert_eq!(many(2, "use crate::m0::Nowhere;", two), "?Missing");
    // Each module takes the name from the other one, so nobody has it.
    let named = |i: usize| format!("pub use crate::m{}::a as a;", 1 - i);
    assert_eq!(many(2, "use crate::m0::a::b;", named), "?Missing");
}

#[test]
fn a_long_chain_of_forwards_ends_on_a_small_stack() {
    let next = |i: usize| format!("pub use crate::m{}::a;", i + 1);
    assert_eq!(many(300, "use crate::m0::a::b;", next), "?Ambiguous");
}

#[test]
fn files_declared_twice_at_each_level_do_not_multiply() {
    let twice = |i: usize| {
        let file = format!("#[path = \"m{}.rs\"]\n", i + 1);
        format!("{file}mod a;\n{file}mod b;")
    };
    // The search for modules is cut off, the import itself is still exact.
    assert_eq!(many(40, "use crate::m0::Nowhere;", twice), "?Missing");
}

#[test]
fn large_and_deep_files_are_read_in_time() {
    let sources = [
        "mod a;\n".repeat(60_000),
        "#[cfg(x)]\n".repeat(50_000) + "mod a;",
        format!("fn f() {{ <T>{}; }}", "::a".repeat(100_000)),
        format!("use a{};", "::a".repeat(100_000)),
        (0..40_000)
            .map(|i| format!("use crate::m{i}::*;\n"))
            .collect(),
        "m!(a::b);\n".repeat(50_000),
        "fn f() { ".to_owned() + &"!".repeat(100_000) + "a::b }",
    ];
    let mut answers = 0;
    for source in sources {
        let got = small(move || {
            // A tree over its limits is an error, never a crash.
            let read = module(&source);
            read.map(|m| {
                let files = [("a.rs", Some(&m))];
                let index = Index::new(files, []);
                let mut answers = 0;
                for import in m.imports.iter().take(2_000) {
                    let found = index.resolve("a.rs", import);
                    answers += usize::from(found != Found::default());
                }
                answers
            })
        });
        answers += got.unwrap_or(0);
    }
    // The files with many items are read and looked up, not only refused.
    assert!(answers >= 4_000, "{answers}");
}

#[test]
fn a_manifest_with_open_brackets_ends() {
    let toml = "[dependencies]\na = [\n".to_owned() + &"x = [\n".repeat(150_000);
    assert_eq!(
        small(move || all(
            &[("Cargo.toml", toml.as_str()), ("a.rs", "use a::b;")],
            "a.rs"
        )),
        ["?Missing"]
    );
}

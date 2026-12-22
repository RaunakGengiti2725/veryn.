use super::*;
use crate::universal::{self, Grammar};

fn module(source: &str) -> Option<Module> {
    let tree = universal::parse(Grammar::Go, source.as_bytes()).ok()?;
    (!tree.root_node().has_error()).then(|| read(tree.root_node(), source))
}

/// Every import of one file: the targets, `+` before a passage, `?` before a reason.
fn all(files: &[(&str, &str)], importer: &str) -> Vec<String> {
    let (code, manifests): (Vec<_>, Vec<_>) = files.iter().partition(|(p, _)| p.ends_with(".go"));
    let modules: Vec<_> = code.iter().map(|(p, s)| (*p, module(s))).collect();
    let index = Index::new(modules.iter().map(|(p, m)| (*p, m.as_ref())), manifests);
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

const MOD: (&str, &str) = (
    "go.mod",
    "module example.com/app // here\n\ngo 1.24\n\nrequire (\n\tgithub.com/x v1.0.0 // indirect\n)\n",
);

fn one(source: &str) -> String {
    let files = [
        MOD,
        (
            "pay/a.go",
            "package pay\nfunc Do() {}\ntype T struct{}\nconst (\n  A, B = 1, 2\n)\n",
        ),
        (
            "pay/b.go",
            "package pay\nvar V = 1\nfunc (T) Do2() { type Inner int }\n",
        ),
        ("pay/a_test.go", "package pay\nfunc Do() {}\n"),
        ("odd-name/x.go", "package odd\nfunc F() {}\n"),
        ("cmd/main.go", source),
    ];
    all(&files, "cmd/main.go").join(" | ")
}

#[test]
fn the_used_name_decides_between_the_files_of_a_package() {
    for (body, want) in [
        (
            "import \"example.com/app/pay\"\nfunc f() { pay.Do() }",
            "pay/a.go +pay/b.go",
        ),
        (
            "import \"example.com/app/pay\"\nvar x pay.T",
            "pay/a.go +pay/b.go",
        ),
        (
            "import \"example.com/app/pay\"\nvar x = pay.B",
            "pay/a.go +pay/b.go",
        ),
        (
            "import \"example.com/app/pay\"\nvar x = pay.V",
            "pay/b.go +pay/a.go",
        ),
        (
            "import \"example.com/app/pay\"\nvar x = pay.V + pay.A",
            "pay/a.go pay/b.go",
        ),
        (
            "import p \"example.com/app/pay\"\nvar x = p.V",
            "pay/b.go +pay/a.go",
        ),
        (
            "import . \"example.com/app/pay\"\nvar x = V",
            "pay/a.go pay/b.go",
        ),
        ("import _ \"example.com/app/pay\"", "+pay/a.go +pay/b.go"),
        (
            "import `example.com/app/odd-name`\nvar x = odd.F",
            "odd-name/x.go",
        ),
        (
            "import \"example.com/app/pay\"\nvar x = pay.Inner",
            "+pay/a.go +pay/b.go",
        ),
        (
            "import (\n  \"fmt\"\n  \"example.com/app/pay\"\n  \"example.com/app/gone\"\n  \"github.com/x/y\"\n  \"C\"\n)",
            "outside | +pay/a.go +pay/b.go | ?Missing | outside | outside",
        ),
        ("import \"example.com/application\"", "?Missing"),
        ("import \"github.com/xx/y\"", "?Missing"),
        ("import \"net/http\"", "outside"),
        ("import \"./pay\"", "?Missing"),
        (
            "// import \"example.com/app/pay\"\nvar s = `import \"example.com/app/pay\"`",
            "",
        ),
    ] {
        assert_eq!(one(&format!("package main\n{body}\n")), want, "{body}");
    }
}

#[test]
fn lines_and_order_are_those_of_the_source() {
    let read = module("package a\n\nimport \"x\"\nimport (\n\ty \"y\"\n\t\"z\"\n)\n").unwrap();
    let lines: Vec<_> = read
        .imports
        .iter()
        .map(|i| (i.path.as_str(), i.line))
        .collect();
    assert_eq!(lines, [("x", 3), ("y", 5), ("z", 6)]);
    assert_eq!(module("package a\nfunc ("), None);
}

#[test]
fn several_modules() {
    let code = "package main\nimport \"example.com/lib/sub\"\nvar x = sub.V\n";
    let lib = ("lib/sub/s.go", "package sub\nvar V = 1\n");
    let lib_mod = ("lib/go.mod", "module example.com/lib\n");
    let main = ("app/main.go", code);
    let app = "module example.com/app\nrequire example.com/lib v1.0.0\n";
    let with = |files: &[(&str, &str)]| {
        let mut files = files.to_vec();
        files.extend([lib, lib_mod, main]);
        all(&files, "app/main.go").join(" | ")
    };
    // The published version counts, not the folder.
    assert_eq!(with(&[("app/go.mod", app)]), "?Ambiguous");
    let line = format!("{app}replace example.com/lib => ../lib\n");
    assert_eq!(with(&[("app/go.mod", &line)]), "lib/sub/s.go");
    let block = format!("{app}replace (\n  example.com/lib v1.0.0 => ../lib // local\n)\n");
    assert_eq!(with(&[("app/go.mod", &block)]), "lib/sub/s.go");
    let work = ("go.work", "go 1.24\nuse (\n  ./app\n  ./lib\n)\n");
    assert_eq!(with(&[("app/go.mod", app), work]), "lib/sub/s.go");
    let other = ("go.work", "use ./lib\n");
    assert_eq!(with(&[("app/go.mod", app), other]), "?Ambiguous");
}

#[test]
fn without_a_module_nothing_is_guessed() {
    let files = [
        ("pay/a.go", "package pay\nfunc Do() {}\n"),
        (
            "main.go",
            "package main\nimport \"example.com/app/pay\"\nimport \"fmt\"\n",
        ),
    ];
    assert_eq!(all(&files, "main.go"), ["?Missing", "outside"]);
}

#[test]
fn vendored_code_and_a_file_that_does_not_parse() {
    let files = [
        MOD,
        ("vendor/github.com/x/y/y.go", "package y\nfunc F() {}\n"),
        ("bad/a.go", "package bad\nfunc ("),
        (
            "main.go",
            "package main\nimport \"github.com/x/y\"\nimport \"example.com/app/bad\"\nvar x = y.F\nvar z = bad.F\n",
        ),
    ];
    assert_eq!(
        all(&files, "main.go"),
        ["vendor/github.com/x/y/y.go", "+bad/a.go"]
    );
}

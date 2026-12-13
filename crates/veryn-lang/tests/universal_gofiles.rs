use veryn_core::{
    evidence::UnknownCause,
    id::{RepoPath, SemanticKey, SiteKey},
};
use veryn_lang::universal::{Diagnostic, Grammar, Location, SyntaxIndex, index, index_batch};

const SRC: &[u8] = b"package p\nfunc f(){check();publish()}\n";

fn unsupported(offset: usize, line: usize) -> Diagnostic {
    Diagnostic {
        cause: UnknownCause::UnsupportedConstruct,
        location: Location {
            offset,
            line,
            column: 1,
        },
    }
}

// Only the path component of an observed symbol or site should change.
fn at_path(mut control: SyntaxIndex, path: &RepoPath) -> SyntaxIndex {
    let rebase = |key: &SemanticKey| {
        SemanticKey::new(path.clone(), key.qualified_symbol(), key.disambiguator()).unwrap()
    };
    control.module = rebase(&control.module);
    for def in &mut control.definitions {
        def.key = rebase(&def.key);
    }
    for call in &mut control.calls {
        call.key = SiteKey::new(
            rebase(call.key.function()),
            call.key.kind(),
            call.key.callee_hint(),
            call.key.ordinal(),
        );
    }
    control
}

fn assert_calls(result: &SyntaxIndex) {
    let names: Vec<_> = result
        .calls
        .iter()
        .map(|call| call.name.as_deref())
        .collect();
    assert_eq!(names, [Some("check"), Some("publish")]);
}

#[test]
fn go_name_flagged() {
    let mut expected = index(Grammar::Go, &RepoPath::new("svc/x.go").unwrap(), SRC).unwrap();
    assert_eq!(expected.definitions.len(), 1);
    expected.complete = false;
    expected.diagnostics = vec![unsupported(0, 1)];
    for name in [
        "svc/x_linux.go",
        "svc/x_windows.go",
        "svc/x_wasip1.go",
        "svc/x_amd64.go",
        "svc/x_linux_amd64.go",
        "svc/linux_amd64.go",
        "svc/one_arm.go",
        "svc/x_linux_test.go",
        "svc/x_test.go",
        "svc/x_linux.pb.go",
        "svc/_x.go",
        "svc/.x.go",
        "svc/testdata/x.go",
        "testdata/x.go",
        "a/testdata/b/x.go",
        "svc/_dir/x.go",
        "_x/y/z.go",
        ".hidden/x.go",
        "a/.b/c/x.go",
        "svc/x_linux",
        "svc/x_linux_test.pb.go",
    ] {
        let path = RepoPath::new(name).unwrap();
        let result = index(Grammar::Go, &path, SRC).unwrap();
        assert_calls(&result);
        assert_eq!(result, at_path(expected.clone(), &path), "{name}");
    }
}

#[test]
fn go_name_unconstrained() {
    for name in [
        "svc/x.go",
        "x.go",
        "svc/linux.go",
        "svc/amd64.go",
        "svc/linux_x.go",
        "svc/x_unix.go",
        "svc/x_linuxy.go",
        "svc/x_Linux.go",
        "svc/x_test.pb.go",
        "svc/x_tests.go",
        "svc/my_testdata.go",
        "svc/testdata_x/x.go",
        "svc/my_dir/x.go",
        "svc/dir_/x.go",
        "svc/x.y/z.go",
        "svc/d.ir/x.go",
        "svc/testdata.go",
        "svc/x_linux/y.go",
        "svc/linux_test.pb.go",
    ] {
        let result = index(Grammar::Go, &RepoPath::new(name).unwrap(), SRC).unwrap();
        assert!(result.complete, "{name}");
        assert!(result.diagnostics.is_empty(), "{name}");
        assert_calls(&result);
    }
}

#[test]
fn go_name_with_directive() {
    let src = b"// header\n//go:build linux\n\npackage p\nfunc f(){check();publish()}\n";
    let path = RepoPath::new("svc/x_linux.go").unwrap();
    let result = index(Grammar::Go, &path, src).unwrap();
    assert!(!result.complete);
    assert_eq!(result.diagnostics, [unsupported(0, 1), unsupported(10, 2)]);
    assert_calls(&result);
}

#[test]
fn go_rule_only_go() {
    for (grammar, src, plain, names) in [
        (
            Grammar::Python,
            "def f():\n    check()\n    publish()\n",
            "svc/x.py",
            &[
                "svc/x_linux.py",
                "svc/_x.py",
                "svc/testdata/x.py",
                "svc/_dir/x.py",
                ".hidden/x.py",
            ][..],
        ),
        (
            Grammar::Rust,
            "fn f(){check();publish();}\n",
            "svc/x.rs",
            &["svc/x_test.rs"][..],
        ),
    ] {
        let control = index(grammar, &RepoPath::new(plain).unwrap(), src.as_bytes()).unwrap();
        assert!(control.complete && control.diagnostics.is_empty());
        for name in names {
            let path = RepoPath::new(name).unwrap();
            let result = index(grammar, &path, src.as_bytes()).unwrap();
            assert_eq!(result, at_path(control.clone(), &path), "{name}");
        }
    }
}

#[test]
fn go_batch_paths() {
    let paths = [
        "svc/x.go",
        "svc/x_linux.go",
        "svc/testdata/x.go",
        "svc/y.go",
    ]
    .map(|name| RepoPath::new(name).unwrap());
    let files = paths.each_ref().map(|path| (Grammar::Go, path, SRC));
    let expected = files.map(|(grammar, path, src)| index(grammar, path, src));
    assert_eq!(index_batch(&files), expected);
}

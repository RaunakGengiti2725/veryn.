use std::{fs, path::Path};
use veryn_core::{evidence::UnknownCause, id::RepoPath};
use veryn_lang::shared::map_batch;
use veryn_lang::universal::{Diagnostic, Grammar, Location, MAX_DEPTH, index, index_batch};

fn check(src: &str, valid: bool) {
    let path = RepoPath::new("svc/layout.py").unwrap();
    let result = index(Grammar::Python, &path, src.as_bytes());
    eprintln!(
        "{src:?}: {:?}",
        result.as_ref().map(|i| (i.complete, &i.diagnostics))
    );
    if valid {
        let i = result.unwrap();
        assert!(i.complete && i.diagnostics.is_empty(), "{src:?}");
    } else {
        assert_eq!(result, Err(UnknownCause::ParseError), "{src:?}");
    }
}

#[test]
fn layout_rejects_cpython_errors() {
    for src in [
        "def f():\n    a()\n        b()",
        "def f():\n    if a:\n    b()",
        "def f():\n    if a:\n        b()\n      c()",
        "def f():\nb()",
        "def f():\n    if a:\n\tb()\n        c()",
        "    a()",
        "if a:\n    # c\nb()",
        "while a:\nb()",
        "for x in xs:\nb()",
        "with x:\nb()",
        "try:\nb()\nexcept: pass",
        "class A:\nb()",
        "async def f():\nb()",
        "match x:\ncase 1: pass",
        "match x:\n    case 1:\n    b()",
        "if a: b()\n    c()",
        "def f():\n    if a: b()\n        c()",
        "@dec\n    def f(): pass",
        "class A:\n    @dec\n        def f(): pass",
        "@one\n  @two\ndef f(): pass",
        "if a:\n\x0c    b()\n        c()",
        "if a:\n\tb()\n        c()",
        "if a:\n        b()\n\tc()",
        "if a:\n \tb()\n\t c()",
        "# comment \\\n    b()",
        "def f():\n    a()\n        b()\ninvalid =",
        "def f(:\n    if a:\n    b()\n",
    ] {
        check(src, false);
    }
    for (head, clause) in [
        ("if a", "else"),
        ("if a", "elif b"),
        ("try", "except"),
        ("try", "finally"),
    ] {
        for (indent, rule) in [
            ("  ", "orphan clause keyword"),
            ("      ", "clause alignment"),
        ] {
            eprintln!("{clause}: {rule}");
            check(
                &format!("def f():\n    {head}:\n        b()\n{indent}{clause}: c()"),
                false,
            );
        }
    }
}

#[test]
fn layout_fails_closed_on_lone_cr() {
    // D322: CPython accepts these, but a parser that ends comments only
    // at LF can hide a call after a lone CR.
    let path = RepoPath::new("svc/layout.py").unwrap();
    for src in [
        "# c\rb()\n",
        "x = 1  # c\rb()\n",
        "a()\rb()",
        "a()\r",
        "s = \"\"\"a\rb\"\"\"\n",
    ] {
        check(src, false);
        let mapped = map_batch(&[(Grammar::Python, &path, src.as_bytes())]);
        assert_eq!(mapped[0], Err(UnknownCause::ParseError), "{src:?}");
    }
    for (src, calls) in [("a()\r\nb()\r\n", 2), ("def f():\r\n    pass\r\n", 0)] {
        check(src, true);
        let mapped = map_batch(&[(Grammar::Python, &path, src.as_bytes())]);
        let file = mapped[0].as_ref().unwrap();
        assert!(file.complete, "{src:?}");
        assert_eq!(file.index.calls.len(), calls, "{src:?}");
    }
}

#[test]
fn layout_fails_closed_on_line_start_continuation() {
    let path = RepoPath::new("svc/layout.py").unwrap();
    let neighbour = RepoPath::new("svc/other.py").unwrap();
    let handler = "def handler(user, doc):\n    if authorized(user, doc):\n        log()\n    \\\n        delete(doc)\n";
    let mut failures = Vec::new();
    for src in [
        // CPython places the last call outside the inner guard.
        handler,
        &handler.replace('\n', "\r\n"),
        "if a:\n    if b:\n        c()\n    \\\n        d()\n",
        // CPython raises IndentationError.
        "def f():\n    a()\n  \\\n    b()\n",
        "if x:\n    if y:\n        a()\n  \\\n      \\\n        b()\n",
        // D332: fail closed by design even though CPython accepts these.
        "def f():\n    a()\n    \\\nb()\n",
        "def f():\n    a()\n\\\n    b()\n",
        "if a:\n    b()\n\\\nc()\n",
        "def f():\n    a()\n    \\\n    b()\n",
        "if a:\n  \\\n    b()\n",
        "def f():\n    if x:\n        a()\n        \\\n    b()\n",
        "if x:\n    a()\n    \\\n\\\n  b()\n",
        "if x:\n    if y:\n        a()\n\t\\\n        b()\n",
        "def f():\n    pass\n\\\n    \\\nb()\n",
        "if a:\n    b()\n\\\nelse:\n    c()\n",
        "class A:\n    @dec\n    \\\n    def f(self): pass\n",
        "if a:\n    b()\n\x0c    \\\n    c()\n",
    ] {
        let indexed = index(Grammar::Python, &path, src.as_bytes());
        let mapped = map_batch(&[
            (Grammar::Python, &path, src.as_bytes()),
            (Grammar::Python, &neighbour, b"ok()\n"),
        ]);
        assert!(mapped[1].as_ref().unwrap().complete, "{src:?}");
        if indexed != Err(UnknownCause::ParseError) || mapped[0] != Err(UnknownCause::ParseError) {
            failures.push(src.to_owned());
        }
    }
    assert!(failures.is_empty(), "Expected ParseError: {failures:?}");
}

#[test]
fn layout_keeps_inline_continuations() {
    let path = RepoPath::new("svc/layout.py").unwrap();
    let mut failures = Vec::new();
    for src in [
        "def f():\n    if x:\n        a(); \\\n    b()\n",
        "def f():\n    if x: a(); \\\n  b()\n",
        "if a:\n    # c \\\n    b()\n",
        "s = \"\"\"\n    \\\nx\"\"\"\nb()\n",
        "def f():\n    y = 1 + \\\n            2\n    return y\n",
    ] {
        let indexed = index(Grammar::Python, &path, src.as_bytes());
        let mapped = map_batch(&[(Grammar::Python, &path, src.as_bytes())]);
        // The syntax index is complete even when the mapping profile
        // reports unsupported expressions or escape sequences.
        if !indexed.is_ok_and(|i| i.complete && i.diagnostics.is_empty())
            || !mapped[0].as_ref().is_ok_and(|f| {
                f.index.complete
                    && f.index.diagnostics.is_empty()
                    && f.complete == f.unsupported.is_empty()
            })
        {
            failures.push(src);
        }
    }
    assert!(
        failures.is_empty(),
        "Expected complete indexes: {failures:?}"
    );
}

#[test]
fn layout_accepts_valid() {
    for src in [
        "if a:\n \x0c b()",
        "\x0cdef f():\n    pass\n",
        "a()\n\x0c\nb()\n",
        "def f():\n    a()\n\x0c\n    b()\n",
        "def f():\n\x0c    a()\n",
        "class A:\n    x = 1\n\x0c\n    def f(self): pass\n",
        "if a:\n    \x0c\tb()\n\tc()\n",
        "if a:\n# low\n\n    b()\n        # high\n    c()\n# gap\nelse:\n    d()\n",
        "x = 1 + \\\n        2",
        "a(); \\\n    b()",
        "if x:\n    a(); \\\nb()",
        "if x:\n    a = (\n1\n    )\n    b = [\n2]\n    c = {\n3:4}",
        "def f():\n    x = '''one\ntwo\nthree'''\n    return x",
        "if a: b()\nclass A: pass\ndef f(): return 1",
        "a(); b()",
        "if a:\n\tb()\n\tif c:\n\t\td()",
        "@one\n@two\nasync def f():\n    pass",
        "if a:\n    b()\nelif c:\n    d()\nelse: pass",
        "try: a()\nexcept X: b()\nelse: c()\nfinally: d()",
        "try:\n    a()\nexcept* X:\n    b()",
        "match x:\n    case 1: pass\n    case _:\n        b()",
        "class A:\n    @dec\n    def f(self):\n        def g(): pass\n        return g",
        "if (\n  a\n): b()",
        "a()",
        "# only\n    # comments",
        "if x:\n   # else:\n    text = '''abc\n   else:\n'''\n",
        "if a:\n    x = 1 + \\\n2\n    b()\n",
        "if a:\r\n    x = 1 + \\\r\n2\r\n    b()\r\n",
    ] {
        check(src, true);
    }
    let path = RepoPath::new("svc/layout.py").unwrap();
    for (src, offset, line, column) in [
        ("def broken(x):\n    mark(x\n", 19, 2, 5),
        ("def broken(:\n", 11, 1, 12),
        ("def f(:\n    pass\n", 6, 1, 7),
    ] {
        let i = index(Grammar::Python, &path, src.as_bytes()).unwrap();
        eprintln!("{src:?}: {:?}", i.diagnostics);
        assert!(!i.complete);
        assert_eq!((i.definitions.len(), i.calls.len()), (1, 0));
        assert_eq!(
            i.diagnostics,
            [Diagnostic {
                cause: UnknownCause::ParseError,
                location: Location {
                    offset,
                    line,
                    column
                },
            }]
        );
    }
}

#[test]
fn layout_corpus_unchanged() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut dirs = vec![root.join("fixtures")];
    let mut files = Vec::new();
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            if entry.file_type().unwrap().is_dir() {
                dirs.push(entry.path());
            } else if entry.path().extension().is_some_and(|ext| ext == "py") {
                files.push(entry.path());
            }
        }
    }
    assert!(!files.is_empty());
    files.sort();
    for file in files {
        let name = file.strip_prefix(&root).unwrap().to_str().unwrap();
        let path = RepoPath::new(name).unwrap();
        let i = index(Grammar::Python, &path, &fs::read(&file).unwrap()).unwrap();
        eprintln!(
            "{name}: complete={} definitions={} calls={} diagnostics={}",
            i.complete,
            i.definitions.len(),
            i.calls.len(),
            i.diagnostics.len()
        );
    }
}

#[test]
fn layout_batch_isolation() {
    let paths = ["svc/a.py", "svc/layout.py", "svc/b.py"].map(|s| RepoPath::new(s).unwrap());
    let files = [
        (Grammar::Python, &paths[0], b"a()".as_slice()),
        (Grammar::Python, &paths[1], b"if a:\nb()"),
        (Grammar::Python, &paths[2], b"def f(): c()"),
    ];
    let expected = files.map(|(g, p, s)| index(g, p, s));
    assert_eq!(expected[1], Err(UnknownCause::ParseError));
    for n in [0, 2] {
        assert!(expected[n].as_ref().unwrap().complete);
    }
    for order in [[0, 1, 2], [2, 1, 0], [1, 2, 0]] {
        let result = index_batch(&order.map(|n| files[n]));
        eprintln!(
            "{order:?}: {:?}",
            result
                .iter()
                .map(|r| r.as_ref().map(|i| i.complete))
                .collect::<Vec<_>>()
        );
        assert_eq!(result, order.map(|n| expected[n].clone()));
    }
}

#[test]
fn layout_deep_input() {
    let depth = MAX_DEPTH - 10;
    check(
        &format!("{}1{}", "[".repeat(depth), "]".repeat(depth)),
        true,
    );
}

#[test]
fn layout_other_grammars_unchanged() {
    for (g, name) in [
        (Grammar::Ruby, "svc/layout.rb"),
        (Grammar::Javascript, "svc/layout.js"),
        (Grammar::Typescript, "svc/layout.ts"),
    ] {
        let i = index(g, &RepoPath::new(name).unwrap(), b"    a()\n        b()").unwrap();
        eprintln!(
            "{name}: {} {} {}",
            i.complete,
            i.calls.len(),
            i.diagnostics.len()
        );
        assert!(i.complete && i.diagnostics.is_empty());
        assert_eq!(i.calls.len(), 2);
    }
}

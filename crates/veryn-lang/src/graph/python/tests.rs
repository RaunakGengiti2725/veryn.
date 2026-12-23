use super::*;
use crate::{
    resolve::{Request, Resolver},
    universal::{self, Grammar},
};
use veryn_core::{
    id::RepoPath,
    snapshot::{FileEntry, Language, PolicySource, Snapshot},
};

fn module(source: &str) -> Option<Module> {
    let tree = universal::parse(Grammar::Python, source.as_bytes()).ok()?;
    (!tree.root_node().has_error()).then(|| read(tree.root_node(), source))
}

/// Every import of one file: the targets, `+` before a package, `?` before a reason.
fn all(files: &[(&str, &str)], importer: &str) -> Vec<String> {
    let (code, manifests): (Vec<_>, Vec<_>) = files.iter().partition(|(p, _)| p.ends_with(".py"));
    let modules: Vec<_> = code.iter().map(|(p, s)| (*p, module(s))).collect();
    let index = Index::new(modules.iter().map(|(p, m)| (*p, m.as_ref())), manifests);
    let this = modules.iter().find(|(p, _)| *p == importer).unwrap();
    this.1
        .as_ref()
        .unwrap()
        .imports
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

/// One statement in `importer` beside the given files.
fn one(importer: &str, statement: &str, files: &[(&str, &str)]) -> String {
    let mut files = files.to_vec();
    files.push((importer, statement));
    all(&files, importer).join(" | ")
}

#[test]
fn every_form_of_the_statement_is_read_with_its_line() {
    let source = "import a, b . c as d\nfrom .. x import (\n    y as z,\n    w,\n)\nfrom . import *\n\
        def f():\n    import inner\nclass C:\n    from k import v\nif TYPE_CHECKING:\n    import t\n\
        try:\n    import u\nexcept ImportError:\n    import w\nfrom __future__ import annotations\n";
    let read: Vec<_> = module(source)
        .unwrap()
        .imports
        .into_iter()
        .map(|i| format!("{} {} [{}]", i.line, i.specifier, i.names.join(",")))
        .collect();
    assert_eq!(
        read,
        [
            "1 a []",
            "1 b.c []",
            "2 ..x [y,w]",
            "6 . [*]",
            "8 inner []",
            "10 k [v]",
            "12 t []",
            "14 u []",
            "16 w []",
            "17 __future__ []",
        ]
    );
    // CRLF gives the same.
    let crlf = module(&source.replace('\n', "\r\n")).unwrap();
    assert_eq!(crlf.imports, module(source).unwrap().imports);
}

#[test]
fn text_that_only_looks_like_an_import_is_none() {
    let source = "x = 'import a'\n# import b\n\"\"\"\nimport c\n\"\"\"\nimporter = 1\n";
    assert_eq!(module(source).unwrap().imports, []);
}

#[test]
fn a_file_with_a_syntax_error_is_not_read() {
    assert_eq!(module("import a\ndef (:\n"), None);
}

#[test]
fn project_layouts() {
    let backend = [
        ("backend/app/__init__.py", ""),
        ("backend/app/models.py", "User = 1"),
        ("backend/app/api/__init__.py", ""),
        ("backend/app/api/deps.py", ""),
    ];
    for importer in [
        "backend/app/main.py",
        "backend/tests/api/test_a.py",
        "backend/run.py",
    ] {
        assert_eq!(
            one(importer, "from app.models import User", &backend),
            "backend/app/models.py +backend/app/__init__.py"
        );
        assert_eq!(
            one(importer, "from app.api import deps", &backend),
            "backend/app/api/deps.py +backend/app/__init__.py +backend/app/api/__init__.py"
        );
    }
    let src = [
        ("src/pkg/__init__.py", "from .core import run"),
        ("src/pkg/core.py", ""),
    ];
    assert_eq!(
        one("tests/test_a.py", "from pkg import run", &src),
        "src/pkg/__init__.py"
    );
    assert_eq!(
        one("tests/test_a.py", "import pkg.core", &src),
        "src/pkg/core.py +src/pkg/__init__.py"
    );
    // No initializer at all.
    let bare = [("tools/gen/io2.py", "")];
    assert_eq!(
        one("main.py", "from tools.gen import io2", &bare),
        "tools/gen/io2.py"
    );
    assert_eq!(one("main.py", "import tools.gen", &bare), "?Missing");
}

#[test]
fn relative_imports() {
    let files = [
        ("p/__init__.py", ""),
        ("p/a.py", ""),
        ("p/q/__init__.py", ""),
        ("p/q/b.py", ""),
    ];
    for (statement, want) in [
        ("from .b import x", "p/q/b.py"),
        ("from . import b", "p/q/b.py"),
        ("from .. import a", "p/a.py"),
        ("from ..a import x", "p/a.py"),
        ("from ...p.a import x", "p/a.py +p/__init__.py"),
        ("from .... import a", "?Missing"),
        ("from .gone import x", "?Missing"),
        ("from . import gone", "?Missing"),
        ("from . import b, gone", "p/q/b.py ?Missing"),
    ] {
        assert_eq!(one("p/q/c.py", statement, &files), want, "{statement}");
    }
}

/// Nothing may be left, or the import does not count as one that stays in its file.
#[test]
fn an_initializer_that_takes_its_own_names_leads_nowhere() {
    let source =
        "VERSION = 1\ndef f():\n    from . import VERSION\n    from p import VERSION as v\n";
    let own = module(source).unwrap();
    let index = Index::new([("p/__init__.py", Some(&own))], []);
    let found: Vec<_> = own
        .imports
        .iter()
        .map(|import| index.resolve("p/__init__.py", import))
        .collect();
    assert_eq!(found, [Found::default(), Found::default()]);
}

#[test]
fn a_name_of_the_initializer_hides_the_submodule_of_that_name() {
    let settled = "p/__init__.py";
    let below = "p/b.py +p/__init__.py";
    let open = "+p/__init__.py ?Ambiguous";
    for (init, want) in [
        ("", below),
        ("from . import b", below),
        ("from .b import x", below),
        ("from p import b", below),
        ("def f():\n    b = 1", below),
        ("b: int", below),
        ("from .b import b", settled),
        ("from .c import b", settled),
        ("from .b import x as b", settled),
        ("from other import b", settled),
        ("b = 1", settled),
        ("def b(): pass", settled),
        ("class b: pass", settled),
        ("import b", settled),
        ("from .b import x\nb = 1", settled),
        ("if T:\n    from .c import b", open),
        ("try:\n    b = 1\nexcept E:\n    pass", open),
        ("from .c import *", open),
        ("def __getattr__(n): pass", open),
        ("globals()['b'] = 1", open),
        ("def f():\n    global b\n    b = 1", open),
        ("b = 1\ndel b", open),
        ("def (:", open),
    ] {
        let files = [("p/__init__.py", init), ("p/b.py", ""), ("p/c.py", "")];
        assert_eq!(one("main.py", "from p import b", &files), want, "{init}");
    }
}

#[test]
fn star_import_of_a_package() {
    let with = |init| {
        let files = [("p/__init__.py", init), ("p/b.py", "")];
        one("main.py", "from p import *", &files)
    };
    assert_eq!(with("x = 1"), "p/__init__.py");
    assert_eq!(with("__all__ = ['x']\nx = 1"), "p/__init__.py");
    assert_eq!(with("__all__ = ['b']"), "p/__init__.py ?Ambiguous");
    assert_eq!(
        with("__all__ = []\n__all__.append('b')"),
        "p/__init__.py ?Ambiguous"
    );
}

#[test]
fn two_possible_files_are_no_edge() {
    let files = [
        ("app/__init__.py", ""),
        ("app/m.py", ""),
        ("svc/app/__init__.py", ""),
        ("svc/app/m.py", ""),
    ];
    assert_eq!(one("svc/x.py", "import app.m", &files), "?Ambiguous");
    // The nearer package lost the module, the other one still has it.
    assert_eq!(
        one("svc/x.py", "import app.m", &[files[0], files[1], files[2]]),
        "?Ambiguous"
    );
    // A folder that does not enclose the importer is no root.
    assert_eq!(
        one("x.py", "import app.m", &files),
        "app/m.py +app/__init__.py"
    );
    assert_eq!(one("other/x.py", "import app.m", &files[2..]), "?Missing");
    let folders = [("ns/m.py", ""), ("svc/ns/m.py", "")];
    assert_eq!(one("svc/x.py", "import ns.m", &folders), "?Ambiguous");
}

#[test]
fn outside_packages_and_the_standard_library() {
    let files = [
        ("app/__init__.py", ""),
        ("app/logging.py", ""),
        ("app/redis.py", ""),
        ("types.py", ""),
        ("json/readme.py", ""),
    ];
    for (statement, want) in [
        ("import logging", "outside"),
        ("import json", "outside"),
        ("from __future__ import annotations", "outside"),
        // Found if the file runs as a script, else a package from outside.
        ("import redis", "?Missing"),
        ("import types", "?Ambiguous"),
        ("import app.gone", "+app/__init__.py ?Missing"),
        // No manifest declares it.
        ("import numpy.linalg", "?Missing"),
    ] {
        assert_eq!(one("app/x.py", statement, &files), want, "{statement}");
    }
}

#[test]
fn loading_by_a_computed_name_is_unknown() {
    for source in [
        "__import__(name)",
        "importlib.import_module(name)",
        "from importlib import import_module as load\nload(name)",
    ] {
        let got = one("a.py", source, &[]);
        assert!(got.ends_with("?Dynamic"), "{source}: {got}");
    }
    assert_eq!(one("a.py", "load(name)", &[]), "");
}

#[test]
fn a_letter_outside_ascii_is_never_an_edge() {
    let files = [("p/__init__.py", ""), ("p/é.py", "")];
    assert_eq!(one("a.py", "from p import é", &files), "?Missing");
    assert_eq!(one("a.py", "import p.é", &files), "?Missing");
}

#[test]
fn the_order_of_the_files_does_not_matter() {
    let mut files = vec![
        ("p/__init__.py", "from .c import *"),
        ("p/b.py", "from . import c"),
        ("p/c.py", ""),
        ("main.py", "import p.b\nfrom p import c"),
    ];
    let first = all(&files, "main.py");
    files.reverse();
    assert_eq!(all(&files, "main.py"), first);
}

/// The proofs use the stricter lookup. This one may know less, or more where
/// the other refuses, but never names another file.
#[test]
fn agrees_with_the_lookup_of_the_proofs() {
    let paths = [
        "a.py",
        "b.py",
        "a/__init__.py",
        "a/b.py",
        "a/c/__init__.py",
        "a/c/b.py",
        "c/b.py",
        "c/a.py",
        "src/a.py",
        "src/d/__init__.py",
        "src/d/b.py",
    ];
    let names = [
        "a", "b", "a.b", "a.c", "a.c.b", "c", "c.b", "c.a", "d", "d.b", ".b", ".a", ".c", ".c.b",
        "..a", "..b", "..c.b", "...b", "src.a",
    ];
    let mut settled = 0;
    for mask in 1_u32..1 << paths.len() {
        // Each file set in turn, thinned to stay quick.
        if mask % 7 != 0 {
            continue;
        }
        let here: Vec<_> = (0..paths.len())
            .filter(|i| mask >> i & 1 == 1)
            .map(|i| paths[i])
            .collect();
        let snapshot = Snapshot::new(
            here.iter()
                .map(|p| {
                    (
                        RepoPath::new(p).unwrap(),
                        FileEntry::new("", Language::Python),
                    )
                })
                .collect(),
            BTreeMap::new(),
            BTreeSet::new(),
            PolicySource::new(RepoPath::new("policy.toml").unwrap(), ""),
        );
        let strict = Resolver::new(&snapshot);
        let empty = Module::default();
        let index = Index::new(here.iter().map(|p| (*p, Some(&empty))), []);
        for importer in &here {
            for name in names {
                let path = RepoPath::new(importer).unwrap();
                let Ok(want) = strict.resolve(&path, Request::Python(name)).target else {
                    continue;
                };
                let form = if name.starts_with('.') {
                    Form::From
                } else {
                    Form::Module
                };
                let import = Import {
                    form,
                    specifier: name.into(),
                    names: vec!["*".into()],
                    line: 1,
                };
                let got = index.resolve(importer, &import);
                if want.as_str() == *importer {
                    continue;
                }
                if got.targets.is_empty() {
                    assert!(
                        !got.unknown.is_empty(),
                        "{importer} {name} {here:?}: silent"
                    );
                } else {
                    settled += 1;
                    let want = BTreeSet::from([want.as_str().to_owned()]);
                    assert_eq!(got.targets, want, "{importer} {name} {here:?}");
                }
            }
        }
    }
    assert!(settled > 1000, "{settled}");
}

#[test]
fn a_package_is_outside_only_if_a_manifest_declares_it() {
    let project = "[project]\nname = \"x\"\ndependencies = [\n  \"fastapi[standard]>=0.1\", # web\n  'PyYAML',\n]\n\
        [project.optional-dependencies]\ndev = [\"pytest-cov ~= 1\"]\n\
        [tool.poetry.group.dev.dependencies]\nruff = \"^1\"\n[tool.other]\nnames = [\"flask\"]\n";
    for (manifest, source, statement, want) in [
        ("pyproject.toml", project, "import fastapi", "outside"),
        (
            "app/pyproject.toml",
            project,
            "from fastapi.x import y",
            "outside",
        ),
        ("pyproject.toml", project, "import yaml", "outside"),
        ("pyproject.toml", project, "import pytest_cov", "outside"),
        ("pyproject.toml", project, "import ruff", "outside"),
        ("pyproject.toml", project, "import flask", "?Missing"),
        ("pyproject.toml", project, "import starlette", "?Missing"),
        (
            "other/pyproject.toml",
            project,
            "import fastapi",
            "?Missing",
        ),
        (
            "requirements-dev.txt",
            "# flask\n-r base.txt\nredis==5 ; x\n",
            "import redis",
            "outside",
        ),
        (
            "requirements/base.txt",
            "redis\n",
            "import redis",
            "outside",
        ),
        (
            "requirements.txt",
            "# flask\ngit+https://x/flask\n./flask\n",
            "import flask",
            "?Missing",
        ),
        ("notes.txt", "flask\n", "import flask", "?Missing"),
        (
            "Pipfile",
            "[packages]\nflask = \"*\"\n",
            "import flask",
            "outside",
        ),
    ] {
        let got = one("app/x.py", statement, &[(manifest, source)]);
        assert_eq!(got, want, "{manifest}: {statement}");
    }
}

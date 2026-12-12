use super::{Case, MIXED, check_batches, direct};
use std::collections::BTreeSet;
use veryn_core::{evidence::UnknownCause, id::RepoPath};
use veryn_lang::universal::{Grammar, REGISTRY, index_batch};

const fn example(file: &'static str, lang: &'static str, source: &'static str) -> Case {
    Case {
        file,
        lang,
        source,
        owner: "review",
        lines: (1, 4),
        calls: [
            direct(2, 3, "check", "check()"),
            direct(3, 3, "publish", "publish()"),
        ],
    }
}

const EXTRA: &[Case] = &[
    Case {
        calls: [
            direct(2, 3, "check", "check"),
            direct(3, 3, "publish", "publish"),
        ],
        ..example(
            "review.sh",
            "bash",
            "review() {\n  check\n  publish # check\n}",
        )
    },
    example(
        "review.c",
        "c",
        "void review(void) {\n  check();\n  publish(); /* check() */\n}",
    ),
    example(
        "review.cpp",
        "cpp",
        "void review() {\n  check();\n  publish(); // check()\n}",
    ),
    example(
        "review.dart",
        "dart",
        "void review() {\n  check();\n  publish(); // check()\n}",
    ),
    Case {
        lines: (2, 5),
        calls: [
            direct(3, 3, "check", "check()"),
            direct(4, 3, "publish", "publish()"),
        ],
        ..example(
            "review.ex",
            "elixir",
            "defmodule Draft do\ndef review() do\n  check()\n  publish() # check()\nend\nend",
        )
    },
    example(
        "review.js",
        "javascript",
        "function review() {\n  check();\n  publish(); // check()\n}",
    ),
    example(
        "review.kt",
        "kotlin",
        "fun review() {\n  check()\n  publish() // check()\n}",
    ),
    example(
        "review.lua",
        "lua",
        "function review()\n  check()\n  publish() -- check()\nend",
    ),
    example(
        "review.rs",
        "rust",
        "fn review() {\n  check();\n  publish(); // check()\n}",
    ),
    example(
        "review.scala",
        "scala",
        "def review() = {\n  check()\n  publish() // check()\n}",
    ),
    example(
        "review.swift",
        "swift",
        "func review() {\n  check()\n  publish() // check()\n}",
    ),
    example(
        "review.tsx",
        "tsx",
        "function review() {\n  check();\n  publish(); return <span>check()</span>;\n}",
    ),
];

#[test]
fn mixed_registry_parity() {
    let cases: Vec<_> = MIXED.iter().chain(EXTRA).collect();
    let ids: BTreeSet<_> = cases.iter().map(|case| case.lang).collect();
    assert_eq!((cases.len(), ids.len(), REGISTRY.len()), (19, 19, 19));
    assert_eq!(ids, REGISTRY.iter().map(|grammar| grammar.id()).collect());
    check_batches(cases);
}

#[test]
fn mixed_recovery_is_local() {
    let healthy = &MIXED[1];
    let expected = healthy.single();
    assert!(healthy.matches(healthy.source, &expected));
    let (grammar, path, bytes) = healthy.input();
    let broken = RepoPath::new("unfinished.js").unwrap();
    let good = (grammar, &path, bytes);
    let bad = (
        Grammar::Javascript,
        &broken,
        b"function unfinished() { check(".as_slice(),
    );
    let forward = index_batch(&[bad, good]);
    assert_eq!(forward, index_batch(&[bad, good]));
    assert_eq!(forward.len(), 2);
    assert_eq!(forward[1].as_ref(), Ok(&expected));
    let partial = forward[0].as_ref().unwrap();
    assert!(!partial.complete);
    assert!(
        partial
            .diagnostics
            .iter()
            .any(|d| d.cause == UnknownCause::ParseError)
    );
    let reverse = index_batch(&[good, bad]);
    assert_eq!(reverse, index_batch(&[good, bad]));
    assert_eq!(reverse.into_iter().rev().collect::<Vec<_>>(), forward);
}

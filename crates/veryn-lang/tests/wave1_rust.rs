use veryn_core::{
    evidence::UnknownCause,
    id::{ContentDigest, RepoPath},
    ir::Instr,
};
use veryn_lang::{
    shared::{
        Adapter, Kind, MappedUnit, Role, Rule, VERSION, adapter, lower::lower, map,
        validate_adapter,
    },
    universal::{Grammar, Grammar::Rust},
};
fn path() -> RepoPath {
    RepoPath::new("src/demo.rs").unwrap()
}

fn mapped(src: &str) -> MappedUnit {
    let unit = map(Rust, &path(), src.as_bytes()).unwrap();
    assert_eq!(unit.mapping_version, Some(VERSION));
    assert!(!unit.complete, "{src}");
    unit
}

fn rejected(unit: &MappedUnit, syntax: &str, span: std::ops::Range<usize>, cause: UnknownCause) {
    assert_eq!(
        unit.unsupported
            .iter()
            .filter(|d| d.syntax == syntax && d.span == span && d.cause == cause)
            .count(),
        1,
        "{syntax} {span:?}: {:?}",
        unit.unsupported
    );
    if syntax == "source_file" {
        assert!(unit.operations.is_empty());
        assert_eq!(unit.unsupported.len(), 1);
    } else {
        let mut nodes = unit
            .operations
            .iter()
            .filter(|op| op.syntax == syntax && op.span == span);
        assert_eq!(nodes.next().unwrap().kind, Kind::Unsupported);
        assert!(nodes.next().is_none());
    }
}

#[test]
fn rust_adapter_validates() {
    let a = &FROZEN;
    assert_eq!(adapter(a.grammar), Some(a));
    validate_adapter(a).unwrap();
}

#[test]
fn rust_table_equals_admitted_set() {
    use Kind::*;
    let rows = adapter(Rust).unwrap().rules;
    assert_eq!(
        rows.iter().map(|r| (r.node, r.kind)).collect::<Vec<_>>(),
        [
            ("source_file", Module),
            ("identifier", Name),
            ("field_identifier", Name),
            ("arguments", Arguments),
            ("call_expression", Call),
            ("field_expression", Member),
            ("line_comment", Trivia),
            ("block_comment", Trivia)
        ]
    );
}

#[test]
fn rust_macro_call_never_vanishes() {
    // A fieldless Transparent row can look unsupported solely because the
    // walker rejects the unclaimed `macro` field. Pin the boundary as well.
    assert!(
        !adapter(Rust)
            .unwrap()
            .rules
            .iter()
            .any(|rule| { rule.node == "macro_invocation" && rule.kind == Kind::Transparent })
    );
    for text in [
        "m!(sink(x))",
        "println!(\"{}\", sink(x))",
        "vec![sink(x)]",
        "m!{ sink(x) }",
        "sqlx::query!(\"..\", id)",
    ] {
        let stmt = if text.ends_with('}') {
            text.to_owned()
        } else {
            format!("{text};")
        };
        rejected(
            &mapped(&stmt),
            "macro_invocation",
            0..text.len(),
            UnknownCause::UnsupportedConstruct,
        );
        let src = format!("fn f() {{ {stmt} }}");
        let unit = mapped(&src);
        assert_eq!(unit.index.definitions.len(), 1);
        rejected(
            &unit,
            "source_file",
            0..src.len(),
            UnknownCause::UnsupportedConstruct,
        );
    }
}

#[test]
fn rust_cfg_item_stays_unsupported() {
    for attr in [
        "#[cfg(test)]",
        "#[cfg_attr(feature = \"x\", inline)]",
        "#![cfg(feature = \"x\")]",
        "#[r#cfg(test)]",
    ] {
        let inner = attr.starts_with("#!");
        let src = if inner {
            attr.to_owned()
        } else {
            format!("{attr} fn g() {{}}")
        };
        let unit = mapped(&src);
        assert!(!unit.index.complete);
        rejected(
            &unit,
            if inner {
                "inner_attribute_item"
            } else {
                "attribute_item"
            },
            0..attr.len(),
            UnknownCause::UnsupportedConstruct,
        );
    }
}

#[test]
fn rust_receiver_and_path_calls_never_bare() {
    for callee in [
        "ws.save",
        "db::save",
        "crate::db::save",
        "save::<T>",
        "Self::save",
        "<T as Tr>::save",
    ] {
        let src = format!("{callee}(x);");
        let unit = mapped(&src);
        let op = unit
            .operations
            .iter()
            .find(|o| o.role == Role::Callee && o.span == (0..callee.len()))
            .unwrap();
        if callee == "ws.save" {
            assert_eq!(op.kind, Kind::Member);
            assert!(
                unit.operations
                    .iter()
                    .any(|o| o.role == Role::Receiver && o.span == (0..2))
            );
            assert!(
                unit.operations
                    .iter()
                    .any(|o| o.role == Role::Property && o.span == (3..7))
            );
        } else {
            assert_eq!(op.kind, Kind::Unsupported);
        }
        let result = lower(Rust, &path(), src.as_bytes()).unwrap();
        assert!(
            !result
                .bodies
                .iter()
                .flat_map(|b| b.ir.blocks())
                .flat_map(|b| b.instrs())
                .any(|i| matches!(i, Instr::Call { .. })),
            "{src}"
        );
    }
}

#[test]
fn rust_rejected_families_unsupported() {
    // Indexed closures take the same file-level fallback as function items.
    for src in ["fn f() {}", "|x| sink(x);", "move || sink(x);"] {
        let unit = mapped(src);
        assert_eq!(unit.index.definitions.len(), 1);
        rejected(
            &unit,
            "source_file",
            0..src.len(),
            UnknownCause::UnsupportedConstruct,
        );
    }
    for (text, syntax) in [
        ("if x {}", "if_expression"),
        ("if let Some(y)=x {}", "if_expression"),
        ("match x { y if b => y, _=>x }", "match_expression"),
        ("return x", "return_expression"),
        ("x?", "try_expression"),
        ("unsafe {}", "unsafe_block"),
        ("async {}", "async_block"),
        ("f().await", "await_expression"),
        ("loop { break v }", "loop_expression"),
        ("let x=y;", "let_declaration"),
        ("let Some(y)=x else {return};", "let_declaration"),
        ("impl X {}", "impl_item"),
        ("mod m {}", "mod_item"),
        ("macro_rules! m { () => {} }", "macro_definition"),
        ("!x", "unary_expression"),
        ("a && b", "binary_expression"),
    ] {
        let src = if text.ends_with(['}', ';']) {
            text.to_owned()
        } else {
            format!("{text};")
        };
        rejected(
            &mapped(&src),
            syntax,
            0..text.len(),
            UnknownCause::UnsupportedConstruct,
        );
    }
}

#[test]
fn rust_strings_not_constant() {
    for src in [
        "sink(\"a\");",
        "sink(r#\"a\"#);",
        "sink(b\"a\");",
        "format!(\"a{b}\");",
    ] {
        let unit = mapped(src);
        assert!(unit.operations.iter().all(|o| o.kind != Kind::Literal));
        assert!(
            lower(Rust, &path(), src.as_bytes())
                .unwrap()
                .literals
                .is_empty()
        );
    }
    assert!(
        mapped("r#fn(x);")
            .operations
            .iter()
            .any(|o| o.kind == Kind::Name && o.span == (0..4) && o.role == Role::Callee)
    );
}

#[test]
fn rust_fieldless_operand_unsupported() {
    for src in ["ws /*a*/ .save /*b*/ (x);", "ws // a\n.save // b\n(x);"] {
        let unit = mapped(src);
        for (kind, role) in [
            (Kind::Call, Role::Other),
            (Kind::Member, Role::Callee),
            (Kind::Name, Role::Receiver),
            (Kind::Name, Role::Property),
            (Kind::Arguments, Role::Arguments),
        ] {
            assert!(
                unit.operations
                    .iter()
                    .any(|op| op.kind == kind && op.role == role),
                "{kind:?} {role:?}: {:?}",
                unit.operations
            );
        }
        assert_eq!(
            unit.operations
                .iter()
                .filter(|op| op.kind == Kind::Trivia && op.syntax.ends_with("_comment"))
                .count(),
            2
        );
    }
    for (src, syntax, end) in [
        ("f(x $);", "call_expression", 6),
        ("ws. .save(x);", "call_expression", 12),
        ("ws. .save(x);", "field_expression", 9),
        ("ws.;", "field_expression", 3),
    ] {
        let unit = mapped(src);
        rejected(&unit, syntax, 0..end, UnknownCause::ParseError);
        assert!(
            !unit
                .operations
                .iter()
                .any(|op| op.span == (0..end) && matches!(op.kind, Kind::Call | Kind::Member))
        );
    }
}

static FROZEN: Adapter = Adapter {
    grammar: Grammar::Rust,
    version: VERSION,
    hooks: &[],
    rules: &[
        Rule {
            node: "source_file",
            kind: Kind::Module,
            fields: &[],
        },
        Rule {
            node: "identifier",
            kind: Kind::Name,
            fields: &[],
        },
        Rule {
            node: "field_identifier",
            kind: Kind::Name,
            fields: &[],
        },
        Rule {
            node: "arguments",
            kind: Kind::Arguments,
            fields: &[],
        },
        Rule {
            node: "call_expression",
            kind: Kind::Call,
            fields: &[
                ("function", Role::Callee, true),
                ("arguments", Role::Arguments, true),
            ],
        },
        Rule {
            node: "field_expression",
            kind: Kind::Member,
            fields: &[
                ("value", Role::Receiver, true),
                ("field", Role::Property, true),
            ],
        },
        Rule {
            node: "line_comment",
            kind: Kind::Trivia,
            fields: &[],
        },
        Rule {
            node: "block_comment",
            kind: Kind::Trivia,
            fields: &[],
        },
    ],
};
const BASELINE_CASES: [&str; 6] = [
    "if (check(user,ws)) {sink(ws.id)} else {fallback()}",
    "function f(x){const g=()=>x;try{return g()}finally{done()}}",
    "def f(x):\n try:\n  return check(x)\n except Exception:\n  return x",
    "if check(user,ws):\n sink(ws.id)\nelse:\n return",
    "if x:\n",
    "",
];

fn baseline_pins(g: Grammar) -> String {
    let p = RepoPath::new("test").unwrap();
    BASELINE_CASES
        .iter()
        .map(|src| {
            format!(
                "PIN {g:?} {:?} {:?}\n",
                map(g, &p, src.as_bytes()),
                lower(g, &p, src.as_bytes())
            )
        })
        .collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn rust_baseline_digests_unchanged() {
    for (g, pin) in [
        (
            Grammar::Typescript,
            "fc577c240f6094cf21c6482704358310bf617696b8c19fb5782fecc2d7cf59a2",
        ),
        (
            Grammar::Tsx,
            "070b135bfde8863d7289505305340e0a400ef6083e8f07cb7bed1d04fb28a994",
        ),
        (
            Grammar::Python,
            "da69d1cafdd5ee285d7037b8505ece74d8de2caced0ec4c3327390a0717eee7c",
        ),
    ] {
        assert_eq!(
            hex(ContentDigest::of_bytes(baseline_pins(g).as_bytes()).as_bytes()),
            pin,
            "{g:?}"
        );
    }
}

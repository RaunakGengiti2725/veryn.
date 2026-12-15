//! Confined gap reach: a gap inside one plain function stays with that
//! function; an inert intrinsic JSX value invalidates nothing; everything
//! else keeps its file-wide effect.
use veryn_core::id::RepoPath;
use veryn_lang::{
    shared::{
        lower::{Lowered, lower},
        scope::Reach,
    },
    universal::Grammar::{self, Python, Tsx, Typescript},
};

fn unit(g: Grammar, s: &str) -> Lowered {
    lower(g, &RepoPath::new("demo").unwrap(), s.as_bytes()).unwrap()
}

fn reaches(u: &Lowered) -> Vec<Reach> {
    u.inventory
        .lexical
        .unsupported
        .iter()
        .map(|g| g.reach)
        .collect()
}

fn def(u: &Lowered, name: &str) -> usize {
    u.inventory
        .mapped
        .index
        .definitions
        .iter()
        .position(|d| d.key.qualified_symbol() == name)
        .unwrap_or_else(|| panic!("{name}"))
}

fn lowered(u: &Lowered, owner: usize) -> bool {
    u.bodies.iter().any(|b| b.owner == Some(owner))
}

const PY_HEAD: &str = "from docflow.auth import require_publisher\nfrom docflow.store import publish\n\n\ndef straight(user, doc):\n    require_publisher(user, doc)\n    publish(doc)\n\n\n";

const PY_JOIN: &str = "def distinct_join(user, doc, draft, use_draft):\n    if use_draft:\n        require_publisher(user, draft)\n        target = draft\n    else:\n        require_publisher(user, doc)\n        target = doc\n    publish(target)\n";

#[test]
fn reach_conditional_assignment_is_owner() {
    let u = unit(Python, &format!("{PY_HEAD}{PY_JOIN}"));
    let f = def(&u, "distinct_join");
    assert_eq!(reaches(&u), [Reach::Owner(f), Reach::Owner(f)]);
    assert!(!u.inventory.lexical.file_gap());
    // F stops at its first gap; the rest of the file lowers.
    assert!(!lowered(&u, f));
    assert!(lowered(&u, def(&u, "straight")));
    let stop = u
        .gaps
        .iter()
        .find(|g| g.owner == Some(f))
        .expect("gap of F");
    assert_eq!(stop.operation, u.inventory.lexical.unsupported[0].operation);
    // Declarations outside F keep their binding; F's locals do not.
    for d in &u.inventory.lexical.declarations {
        let inside = d.key.scope.owner.qualified_symbol() == "distinct_join";
        if !inside && &*d.key.name == "user" {
            assert_eq!(d.invalid, None, "{d:?}");
        }
        if inside {
            assert!(d.invalid.is_some(), "{d:?}");
        }
    }
    assert!(u.inventory.exports.complete);
}

#[test]
fn reach_nested_definition_stops_with_its_owner() {
    let src = format!(
        "{PY_HEAD}def outer(user, doc, flag):\n    def inner(u, d):\n        require_publisher(u, d)\n        publish(d)\n    if flag:\n        target = doc\n    inner(user, doc)\n"
    );
    let u = unit(Python, &src);
    let f = def(&u, "outer");
    assert_eq!(reaches(&u), [Reach::Owner(f)]);
    let inner = def(&u, "outer::inner");
    assert!(!lowered(&u, f) && !lowered(&u, inner));
    assert!(lowered(&u, def(&u, "straight")));
}

#[test]
fn reach_stays_file_for_escapes() {
    for (why, tail) in [
        (
            "global",
            "def f(user, doc, flag):\n    global target\n    if flag:\n        target = doc\n",
        ),
        (
            "nonlocal",
            "def f(user, doc, flag):\n    target = 0\n    def g():\n        nonlocal target\n        if flag:\n            target = doc\n    g()\n",
        ),
        ("module level", "if flag:\n    target = 1\n"),
        (
            "module name in gap text",
            "def f(user, doc, flag):\n    if flag:\n        target = publish\n",
        ),
        (
            "marker in gap text",
            "def f(user, doc, flag):\n    if flag:\n        target = sys\n",
        ),
        (
            "method",
            "class C:\n    def f(self, doc, flag):\n        if flag:\n            target = doc\n",
        ),
    ] {
        let u = unit(Python, &format!("{PY_HEAD}{tail}"));
        let r = reaches(&u);
        assert!(!r.is_empty(), "{why}");
        assert!(r.contains(&Reach::File), "{why}: {r:?}");
        // The conditional assignment itself never gets a confined reach,
        // even where another gap already makes the file incomplete.
        let ops = &u.inventory.mapped.operations;
        for g in &u.inventory.lexical.unsupported {
            if g.operation.is_some_and(|i| ops[i].syntax == "assignment") {
                assert_eq!(g.reach, Reach::File, "{why}");
            }
        }
        assert!(u.inventory.lexical.file_gap(), "{why}");
        assert!(!u.inventory.exports.complete, "{why}");
    }
}

const TS_HEAD: &str = "import { requirePublisher } from \"./auth\";\nimport { publish } from \"./store\";\nexport function straight(user, doc) {\n  requirePublisher(user, doc);\n  publish(doc);\n}\n";

#[test]
fn reach_intrinsic_jsx_is_value() {
    let u = unit(
        Tsx,
        &format!("{TS_HEAD}export const banner = <p className=\"draft-banner\">Draft</p>;\n"),
    );
    let r = reaches(&u);
    assert!(!r.is_empty());
    assert!(r.iter().all(|r| *r == Reach::Value), "{r:?}");
    assert!(!u.inventory.lexical.file_gap());
    assert!(u.inventory.exports.complete);
    assert!(
        u.inventory
            .lexical
            .declarations
            .iter()
            .all(|d| d.invalid != Some(veryn_lang::shared::scope::Reason::Unsupported))
    );
}

#[test]
fn reach_jsx_with_code_stays_file() {
    for value in [
        "<Banner />",
        "<p>{requirePublisher}</p>",
        "<ui.Banner />",
        "<p {...props} />",
        "<p className={name}>Draft</p>",
    ] {
        let u = unit(Tsx, &format!("{TS_HEAD}export const banner = {value};\n"));
        let r = reaches(&u);
        assert!(!r.is_empty(), "{value}");
        assert!(r.iter().all(|r| *r == Reach::File), "{value}: {r:?}");
        assert!(u.inventory.lexical.file_gap(), "{value}");
    }
}

#[test]
fn reach_typescript_has_no_jsx_value() {
    // A `.ts` file never takes the JSX rule; its gaps keep today's reach.
    let u = unit(
        Typescript,
        &format!("{TS_HEAD}export const banner = <p className=\"draft-banner\">Draft</p>;\n"),
    );
    let r = reaches(&u);
    assert!(!r.is_empty());
    assert!(r.iter().all(|r| *r == Reach::File), "{r:?}");
}

#[test]
fn reach_awaited_receiver_is_owner() {
    let source = |value: &str| {
        format!(
            "from docflow.store import db\n\n\nasync def f(doc_id, flag):\n    if flag:\n        doc = {value}\n"
        )
    };
    let u = unit(Python, &source("await db.load_document(doc_id)"));
    assert_eq!(reaches(&u), [Reach::Owner(def(&u, "f"))]);
    assert!(!u.inventory.lexical.file_gap());
    assert!(u.inventory.exports.complete);

    let u = unit(Python, &source("await await db.load_document(doc_id)"));
    let ops = &u.inventory.mapped.operations;
    let assignment: Vec<_> = u
        .inventory
        .lexical
        .unsupported
        .iter()
        .filter(|g| g.operation.is_some_and(|i| ops[i].syntax == "assignment"))
        .map(|g| g.reach)
        .collect();
    assert_eq!(assignment, [Reach::File]);
    assert!(!u.inventory.exports.complete);
}

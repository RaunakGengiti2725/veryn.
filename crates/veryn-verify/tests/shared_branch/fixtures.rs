//! Inert synthetic branching sources, one small file per case. Nothing here is
//! executed. Paths, imports and policy are the straight-line ones.

use crate::straight::Case;

macro_rules! ts {
    ($params:literal, $($line:literal),* $(,)?) => {
        concat!(
            "import { requirePublisher } from \"./auth\";\n",
            "import { publish } from \"./store\";\n",
            "export function run(", $params, ") {\n",
            $("  ", $line, "\n",)*
            "}\n"
        )
    };
}

macro_rules! py {
    ($params:literal, $($line:literal),* $(,)?) => {
        concat!(
            "from docflow.auth import require_publisher\n",
            "from docflow.store import publish\n",
            "def run(", $params, "):\n",
            $("    ", $line, "\n",)*
        )
    };
}

pub const BOTH_ARMS: Case = Case {
    name: "E1 both_arms",
    ts: ts!(
        "user, doc, urgent",
        "if (urgent) {",
        "  requirePublisher(user, doc);",
        "} else {",
        "  requirePublisher(user, doc);",
        "}",
        "publish(doc);",
    ),
    py: py!(
        "user, doc, urgent",
        "if urgent:",
        "    require_publisher(user, doc)",
        "else:",
        "    require_publisher(user, doc)",
        "publish(doc)",
    ),
};

pub const BOTH_ARMS_COND: Case = Case {
    name: "E2 both_arms_cond",
    ts: ts!(
        "user, doc, urgent, ready",
        "if (urgent && ready) {",
        "  requirePublisher(user, doc);",
        "} else {",
        "  requirePublisher(user, doc);",
        "}",
        "publish(doc);",
    ),
    py: py!(
        "user, doc, urgent, ready",
        "if urgent and ready:",
        "    require_publisher(user, doc)",
        "else:",
        "    require_publisher(user, doc)",
        "publish(doc)",
    ),
};

pub const ONE_ARM: Case = Case {
    name: "E3 one_arm",
    ts: ts!(
        "user, doc, urgent",
        "if (urgent) {",
        "  requirePublisher(user, doc);",
        "}",
        "publish(doc);",
    ),
    py: py!(
        "user, doc, urgent",
        "if urgent:",
        "    require_publisher(user, doc)",
        "publish(doc)",
    ),
};

pub const ONE_ARM_ELSE: Case = Case {
    name: "E4 one_arm_else",
    ts: ts!(
        "user, doc, urgent",
        "let marker = 0;",
        "if (urgent) {",
        "  marker = 1;",
        "} else {",
        "  requirePublisher(user, doc);",
        "}",
        "publish(doc);",
    ),
    py: py!(
        "user, doc, urgent",
        "marker = 0",
        "if urgent:",
        "    marker = 1",
        "else:",
        "    require_publisher(user, doc)",
        "publish(doc)",
    ),
};

/// ONE_ARM_ELSE without the conditional assignment: Python `marker = 1`
/// inside an arm is a lexical gap owned by `run`, which stops the function
/// (SH-TAINT B rule 5). `pass` keeps the same lines and branch shape.
pub const ONE_ARM_ELSE_GAP_FREE: Case = Case {
    name: "E4 one_arm_else (gap-free)",
    ts: ONE_ARM_ELSE.ts,
    py: py!(
        "user, doc, urgent",
        "marker = 0",
        "if urgent:",
        "    pass",
        "else:",
        "    require_publisher(user, doc)",
        "publish(doc)",
    ),
};

pub const EARLY_EXIT: Case = Case {
    name: "E5 early_exit",
    ts: ts!(
        "user, doc, urgent",
        "if (urgent) {",
        "  requirePublisher(user, doc);",
        "} else {",
        "  return;",
        "}",
        "publish(doc);",
    ),
    py: py!(
        "user, doc, urgent",
        "if urgent:",
        "    require_publisher(user, doc)",
        "else:",
        "    return",
        "publish(doc)",
    ),
};

pub const GUARDED_EXIT: Case = Case {
    name: "E6 guarded_exit",
    ts: ts!(
        "user, doc, urgent",
        "if (urgent) {",
        "  requirePublisher(user, doc);",
        "  return;",
        "}",
        "publish(doc);",
    ),
    py: py!(
        "user, doc, urgent",
        "if urgent:",
        "    require_publisher(user, doc)",
        "    return",
        "publish(doc)",
    ),
};

pub const DISTINCT_JOIN: Case = Case {
    name: "E7 distinct_join",
    ts: ts!(
        "user, doc, draft, useDraft",
        "let target;",
        "if (useDraft) {",
        "  requirePublisher(user, draft);",
        "  target = draft;",
        "} else {",
        "  requirePublisher(user, doc);",
        "  target = doc;",
        "}",
        "publish(target);",
    ),
    py: py!(
        "user, doc, draft, use_draft",
        "if use_draft:",
        "    require_publisher(user, draft)",
        "    target = draft",
        "else:",
        "    require_publisher(user, doc)",
        "    target = doc",
        "publish(target)",
    ),
};

pub const PATH_REBOUND: Case = Case {
    name: "E8 path_rebound",
    ts: ts!(
        "user, doc, urgent, draft",
        "requirePublisher(user, doc);",
        "if (urgent) {",
        "  doc = draft;",
        "}",
        "publish(doc);",
    ),
    py: py!(
        "user, doc, urgent, draft",
        "require_publisher(user, doc)",
        "if urgent:",
        "    doc = draft",
        "publish(doc)",
    ),
};

pub const REBOUND_THEN_GUARD: Case = Case {
    name: "E9 rebound_then_guard",
    ts: ts!(
        "user, doc, urgent, draft",
        "let target = doc;",
        "if (urgent) {",
        "  target = draft;",
        "}",
        "requirePublisher(user, target);",
        "publish(target);",
    ),
    py: py!(
        "user, doc, urgent, draft",
        "target = doc",
        "if urgent:",
        "    target = draft",
        "require_publisher(user, target)",
        "publish(target)",
    ),
};

pub const COND_SAME: Case = Case {
    name: "E10 cond_same",
    ts: ts!(
        "user, doc, urgent, draft",
        "const target = urgent ? doc : draft;",
        "requirePublisher(user, target);",
        "publish(target);",
    ),
    py: py!(
        "user, doc, urgent, draft",
        "target = doc if urgent else draft",
        "require_publisher(user, target)",
        "publish(target)",
    ),
};

pub const COND_WRONG: Case = Case {
    name: "E11 cond_wrong",
    ts: ts!(
        "user, doc, urgent, draft",
        "const target = urgent ? doc : draft;",
        "requirePublisher(user, doc);",
        "publish(target);",
    ),
    py: py!(
        "user, doc, urgent, draft",
        "target = doc if urgent else draft",
        "require_publisher(user, doc)",
        "publish(target)",
    ),
};

pub const SHORT_CIRCUIT: Case = Case {
    name: "E12 short_circuit",
    ts: ts!(
        "user, doc, urgent",
        "urgent && requirePublisher(user, doc);",
        "publish(doc);",
    ),
    py: py!(
        "user, doc, urgent",
        "urgent and require_publisher(user, doc)",
        "publish(doc)",
    ),
};

pub const DEFINITE_INIT: Case = Case {
    name: "E13 definite_init",
    ts: ts!(
        "user, doc, urgent",
        "let target;",
        "if (urgent) {",
        "  target = doc;",
        "}",
        "requirePublisher(user, doc);",
        "publish(target);",
    ),
    py: py!(
        "user, doc, urgent",
        "if urgent:",
        "    target = doc",
        "require_publisher(user, doc)",
        "publish(target)",
    ),
};

pub const UNREACHABLE_GUARD: Case = Case {
    name: "E14 unreachable_guard",
    ts: ts!(
        "user, doc, urgent",
        "if (urgent) {",
        "  requirePublisher(user, doc);",
        "} else {",
        "  return;",
        "  requirePublisher(user, doc);",
        "}",
        "publish(doc);",
    ),
    py: py!(
        "user, doc, urgent",
        "if urgent:",
        "    require_publisher(user, doc)",
        "else:",
        "    return",
        "    require_publisher(user, doc)",
        "publish(doc)",
    ),
};

/// E1 to E14, in table order.
pub const CASES: [&Case; 14] = [
    &BOTH_ARMS,
    &BOTH_ARMS_COND,
    &ONE_ARM,
    &ONE_ARM_ELSE,
    &EARLY_EXIT,
    &GUARDED_EXIT,
    &DISTINCT_JOIN,
    &PATH_REBOUND,
    &REBOUND_THEN_GUARD,
    &COND_SAME,
    &COND_WRONG,
    &SHORT_CIRCUIT,
    &DEFINITE_INIT,
    &UNREACHABLE_GUARD,
];

//! Inert synthetic sources, one small file per case. Nothing here is executed.
use veryn_lang::universal::Grammar::{self, Python, Tsx, Typescript};

pub const ALL: [Grammar; 3] = [Typescript, Tsx, Python];

pub fn path(grammar: Grammar) -> &'static str {
    match grammar {
        Typescript => "src/docflow.ts",
        Tsx => "src/docflow.tsx",
        Python => "src/docflow.py",
        other => panic!("no fixture for {other:?}"),
    }
}

pub fn policy(grammar: Grammar) -> String {
    let (auth, check, store, load) = if grammar == Python {
        (
            "docflow.auth",
            "require_publisher",
            "docflow.store",
            "load_doc",
        )
    } else {
        ("./auth", "requirePublisher", "./store", "loadDoc")
    };
    format!(
        r#"schema_version = 0
[[entrypoint]]
match = {{ file = "{file}", export = "run" }}
principal = "param:0"
[[guard]]
callee = {{ import = "{auth}", name = "{check}" }}
kind = "throws"
establishes = {{ pred = "Publisher", args = ["arg:0", "arg:1"] }}
[[implies]]
from = "Publisher(p,r)"
to = "Allowed(p,'publish',r)"
[[sink]]
callee = {{ import = "{store}", name = "publish" }}
action = "publish"
resource = "arg:0"
[[loader]]
callee = {{ import = "{store}", name = "{load}" }}
returns_row = {{ table = "documents", key_arg = 0 }}
"#,
        file = path(grammar)
    )
}

/// `text` with `doc` as a loaded row and not as a parameter of `run`. An object of the caller
/// that goes whole to the sink is Unknown, because a caller can fill it in, so a right program
/// loads it. A wrong program keeps its parameter: on the shared route the load is one more
/// call that is not read, and the missing check would be Unknown and no finding.
#[allow(dead_code)]
pub fn loaded(grammar: Grammar, text: &str) -> String {
    let (names, more, load) = if grammar == Python {
        (
            "import publish\n",
            "import publish, load_doc\n",
            "    doc = load_doc(key)\n",
        )
    } else {
        (
            "{ publish }",
            "{ publish, loadDoc }",
            "  let doc = loadDoc(key);\n",
        )
    };
    assert_eq!(text.matches(names).count(), 1, "{text}");
    let text = text.replace(names, more);
    assert_eq!(text.matches("run(user, doc").count(), 1, "{text}");
    let text = text.replace("run(user, doc", "run(user, key");
    let run = text.find("run(user, key").unwrap();
    let body = run + text[run..].find('\n').unwrap() + 1;
    format!("{}{load}{}", &text[..body], &text[body..])
}

/// The guard's imported name, as the policy spells it.
pub fn guard_name(grammar: Grammar) -> &'static str {
    if grammar == Python {
        "require_publisher"
    } else {
        "requirePublisher"
    }
}

/// A case's source: TypeScript text (shared by TSX) and Python text.
pub struct Case {
    pub name: &'static str,
    pub ts: &'static str,
    pub py: &'static str,
}

impl Case {
    pub fn source(&self, grammar: Grammar) -> &'static str {
        if grammar == Python { self.py } else { self.ts }
    }
}

pub const STRAIGHT: Case = Case {
    name: "straight",
    ts: r#"import { requirePublisher } from "./auth";
import { publish } from "./store";
export function run(user, doc) {
  requirePublisher(user, doc);
  publish(doc);
}
"#,
    py: "from docflow.auth import require_publisher
from docflow.store import publish
def run(user, doc):
    require_publisher(user, doc)
    publish(doc)
",
};

pub const ALIAS: Case = Case {
    name: "alias",
    ts: r#"import { requirePublisher } from "./auth";
import { publish } from "./store";
export function run(user, doc) {
  const target = doc;
  requirePublisher(user, doc);
  publish(target);
}
"#,
    py: "from docflow.auth import require_publisher
from docflow.store import publish
def run(user, doc):
    target = doc
    require_publisher(user, doc)
    publish(target)
",
};

pub const IMPORTED_CHECK: Case = Case {
    name: "imported_check",
    ts: r#"import { requirePublisher as ensurePublisher } from "./auth";
import { publish } from "./store";
export function run(user, doc) {
  ensurePublisher(user, doc);
  publish(doc);
}
"#,
    py: "from docflow.auth import require_publisher as ensure_publisher
from docflow.store import publish
def run(user, doc):
    ensure_publisher(user, doc)
    publish(doc)
",
};

pub const WRONG_RESOURCE: Case = Case {
    name: "wrong_resource",
    ts: r#"import { requirePublisher } from "./auth";
import { publish } from "./store";
export function run(user, doc, draft) {
  requirePublisher(user, draft);
  publish(doc);
}
"#,
    py: "from docflow.auth import require_publisher
from docflow.store import publish
def run(user, doc, draft):
    require_publisher(user, draft)
    publish(doc)
",
};

pub const WRONG_PRINCIPAL: Case = Case {
    name: "wrong_principal",
    ts: r#"import { requirePublisher } from "./auth";
import { publish } from "./store";
export function run(user, doc, reviewer) {
  requirePublisher(reviewer, doc);
  publish(doc);
}
"#,
    py: "from docflow.auth import require_publisher
from docflow.store import publish
def run(user, doc, reviewer):
    require_publisher(reviewer, doc)
    publish(doc)
",
};

pub const REBOUND: Case = Case {
    name: "rebound",
    ts: r#"import { requirePublisher } from "./auth";
import { publish } from "./store";
export function run(user, doc, draft) {
  requirePublisher(user, doc);
  doc = draft;
  publish(doc);
}
"#,
    py: "from docflow.auth import require_publisher
from docflow.store import publish
def run(user, doc, draft):
    require_publisher(user, doc)
    doc = draft
    publish(doc)
",
};

pub const SHADOWED_CHECK: Case = Case {
    name: "shadowed_check",
    ts: r#"import { requirePublisher } from "./auth";
import { publish } from "./store";
export function run(user, doc, hooks) {
  const requirePublisher = hooks.lookup("publisher");
  requirePublisher(user, doc);
  publish(doc);
}
"#,
    py: "from docflow.auth import require_publisher
from docflow.store import publish
def run(user, doc, hooks):
    require_publisher = hooks.lookup(\"publisher\")
    require_publisher(user, doc)
    publish(doc)
",
};

pub const DYNAMIC_CALL: Case = Case {
    name: "dynamic_call",
    ts: r#"import { requirePublisher } from "./auth";
import { publish } from "./store";
export function run(user, doc, checks, kind) {
  checks[kind](user, doc);
  publish(doc);
}
"#,
    py: "from docflow.auth import require_publisher
from docflow.store import publish
def run(user, doc, checks, kind):
    checks[kind](user, doc)
    publish(doc)
",
};

pub const CASES: [&Case; 8] = [
    &STRAIGHT,
    &ALIAS,
    &IMPORTED_CHECK,
    &WRONG_RESOURCE,
    &WRONG_PRINCIPAL,
    &REBOUND,
    &SHADOWED_CHECK,
    &DYNAMIC_CALL,
];

/// (a) The guard's name imported from a different module.
pub const OTHER_MODULE: Case = Case {
    name: "other_module",
    ts: r#"import { requirePublisher } from "./other";
import { publish } from "./store";
export function run(user, doc) {
  requirePublisher(user, doc);
  publish(doc);
}
"#,
    py: "from docflow.other import require_publisher
from docflow.store import publish
def run(user, doc):
    require_publisher(user, doc)
    publish(doc)
",
};

/// (b) A same-spelling top-level local function instead of the import.
pub const LOCAL_FUNCTION: Case = Case {
    name: "local_function",
    ts: r#"import { publish } from "./store";
function requirePublisher(user, doc) {
  return user;
}
export function run(user, doc) {
  requirePublisher(user, doc);
  publish(doc);
}
"#,
    py: "from docflow.store import publish
def require_publisher(user, doc):
    return user
def run(user, doc):
    require_publisher(user, doc)
    publish(doc)
",
};

/// (c) An unrelated function imported from the guard's module.
pub const UNRELATED_IMPORT: Case = Case {
    name: "unrelated_import",
    ts: r#"import { logAccess } from "./auth";
import { publish } from "./store";
export function run(user, doc) {
  logAccess(user, doc);
  publish(doc);
}
"#,
    py: "from docflow.auth import log_access
from docflow.store import publish
def run(user, doc):
    log_access(user, doc)
    publish(doc)
",
};

/// (d) The guard with its arguments swapped.
pub const SWAPPED: Case = Case {
    name: "swapped",
    ts: r#"import { requirePublisher } from "./auth";
import { publish } from "./store";
export function run(user, doc) {
  requirePublisher(doc, user);
  publish(doc);
}
"#,
    py: "from docflow.auth import require_publisher
from docflow.store import publish
def run(user, doc):
    require_publisher(doc, user)
    publish(doc)
",
};

/// (e) An optional call of the guard. TypeScript and TSX only.
pub const OPTIONAL_CALL: &str = r#"import { requirePublisher } from "./auth";
import { publish } from "./store";
export function run(user, doc) {
  requirePublisher?.(user, doc);
  publish(doc);
}
"#;

/// (f) The sink's name imported from a different module: an unbound sink.
pub const OTHER_SINK: Case = Case {
    name: "other_sink",
    ts: r#"import { requirePublisher } from "./auth";
import { publish } from "./other";
export function run(user, doc) {
  requirePublisher(user, doc);
  publish(doc);
}
"#,
    py: "from docflow.auth import require_publisher
from docflow.other import publish
def run(user, doc):
    require_publisher(user, doc)
    publish(doc)
",
};

/// Python only: the guard reached through a module alias, without and with a
/// member write that replaces it before the call. The overwritten module also
/// holds a lowered sibling without calls, which the entry's gap must never be
/// traded for.
pub const MODULE_ALIAS: &str = "import docflow.auth as auth
from docflow.store import publish
def run(user, doc):
    auth.require_publisher(user, doc)
    publish(doc)
";
pub const MODULE_ALIAS_OVERWRITTEN: &str = "import docflow.auth as auth
from docflow.store import publish
auth.require_publisher = f
def run(user, doc):
    auth.require_publisher(user, doc)
    publish(doc)
def audit(user, doc):
    return doc
";

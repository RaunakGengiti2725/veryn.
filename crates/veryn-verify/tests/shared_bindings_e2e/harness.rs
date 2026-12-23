//! Paired runs of one inert source on the TypeScript route (`cold::analyze`)
//! and on the shared route (`bind::shared::report`), with the checks every
//! row shares: the pinned verdicts, the coverage invariants and the rule that
//! the shared route is never more permissive than the TypeScript route.

use std::collections::BTreeSet;

use veryn_core::{
    canon::to_compact_string,
    evidence::UnknownCause as Cause,
    id::RepoPath,
    report::{Finding, Report},
    snapshot::{FileEntry, Language, PolicySource, Snapshot},
    task::{ResolvedClass, TaskState},
};
use veryn_lang::{shared::lower, universal::Grammar};
use veryn_verify::{bind::shared, cold, policy};

/// Every sink rule in the test policies uses one of these call names.
pub const SINK_NAMES: [&str; 3] = ["query", "execute", "publish"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Ts,
    Tsx,
    Py,
}

impl Lang {
    fn grammar(self) -> Grammar {
        match self {
            Lang::Ts => Grammar::Typescript,
            Lang::Tsx => Grammar::Tsx,
            Lang::Py => Grammar::Python,
        }
    }

    fn path(self) -> &'static str {
        match self {
            Lang::Ts => "src/app.ts",
            Lang::Tsx => "src/app.tsx",
            Lang::Py => "src/app.py",
        }
    }

    pub fn tag(self) -> &'static str {
        match self {
            Lang::Ts => "TS",
            Lang::Tsx => "TSX",
            Lang::Py => "PY",
        }
    }
}

/// The SQL dialect, and whether the SQL sink is the imported function or the
/// method of an imported `db` object.
#[derive(Clone, Copy, Debug)]
pub struct Pol {
    pub dialect: &'static str,
    pub method: bool,
}

pub const SQLITE: Pol = Pol {
    dialect: "sqlite",
    method: false,
};
pub const POSTGRES: Pol = Pol {
    dialect: "postgres",
    method: false,
};
pub const SQLITE_DB: Pol = Pol {
    dialect: "sqlite",
    method: true,
};
pub const POSTGRES_DB: Pol = Pol {
    dialect: "postgres",
    method: true,
};

/// What a row must show on every route that runs it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Expect {
    /// Every sink Finding is EstablishedUnderModel.
    Proof,
    /// No Finding is EstablishedUnderModel.
    Never,
    /// The pinned states only (and never more permissive than Oxc).
    Pinned,
}

/// One scenario. `ts` runs as TS and TSX, `py` as Python; each is the entry
/// body (one statement per line, indented here) and the code after the entry.
pub struct Row {
    pub name: &'static str,
    pub pol: Pol,
    pub expect: Expect,
    pub ts: Option<(&'static str, &'static str)>,
    /// The Oxc Findings on TS and TSX, `line:column state` joined by `; `.
    pub oxc: &'static str,
    pub py: Option<(&'static str, &'static str)>,
    /// The shared Findings on Python, same format.
    pub py_pin: &'static str,
    /// The Python entry is a plain `def` instead of `async def`.
    pub py_sync: bool,
    /// Why the Python verdicts differ in class from the TS ones, if they do.
    pub py_differs: &'static str,
    /// Findings expected at each call named like a sink (1 unless stated).
    pub per_sink: usize,
    /// The fourth Python header line, which binds `store`. Replacing it keeps
    /// every line number.
    pub py_store: &'static str,
}

/// The default fourth Python header line.
pub const PY_STORE: &str = "import docflow.store.db as store";

impl Row {
    pub const fn new(name: &'static str, pol: Pol, expect: Expect) -> Self {
        Row {
            name,
            pol,
            expect,
            ts: None,
            oxc: "",
            py: None,
            py_pin: "",
            py_sync: false,
            py_differs: "",
            per_sink: 1,
            py_store: PY_STORE,
        }
    }

    /// Binds `store` on Python with `line` instead of `PY_STORE`.
    pub const fn py_store(mut self, line: &'static str) -> Self {
        self.py_store = line;
        self
    }

    pub const fn py_differs(mut self, reason: &'static str) -> Self {
        self.py_differs = reason;
        self
    }

    pub const fn per_sink(mut self, count: usize) -> Self {
        self.per_sink = count;
        self
    }

    pub const fn ts(mut self, body: &'static str, oxc: &'static str) -> Self {
        self.ts = Some((body, ""));
        self.oxc = oxc;
        self
    }

    pub const fn ts_with(
        mut self,
        body: &'static str,
        extra: &'static str,
        oxc: &'static str,
    ) -> Self {
        self.ts = Some((body, extra));
        self.oxc = oxc;
        self
    }

    pub const fn py(mut self, body: &'static str, pin: &'static str) -> Self {
        self.py = Some((body, ""));
        self.py_pin = pin;
        self
    }

    pub const fn py_with(
        mut self,
        body: &'static str,
        extra: &'static str,
        pin: &'static str,
    ) -> Self {
        self.py = Some((body, extra));
        self.py_pin = pin;
        self
    }

    pub const fn sync(mut self) -> Self {
        self.py_sync = true;
        self
    }

    /// The languages this row runs in.
    pub fn langs(&self) -> Vec<Lang> {
        let mut out = Vec::new();
        if self.ts.is_some() {
            out.extend([Lang::Ts, Lang::Tsx]);
        }
        if self.py.is_some() {
            out.push(Lang::Py);
        }
        out
    }
}

pub fn policy(lang: Lang, pol: Pol) -> String {
    let (auth, db, store, query, publisher) = match lang {
        Lang::Py => (
            "docflow.auth",
            "docflow.store.db",
            "docflow.store",
            "execute",
            "require_publisher",
        ),
        _ => ("./auth", "./db", "./db", "query", "requirePublisher"),
    };
    let sql = if pol.method {
        format!("callee = {{ import = \"{store}\", name = \"db\", method = \"{query}\" }}")
    } else {
        format!("callee = {{ import = \"{db}\", name = \"{query}\" }}")
    };
    format!(
        r#"schema_version = 0
[[entrypoint]]
match = {{ file = "{file}", export = "run" }}
principal = "param:0"
[[guard]]
callee = {{ import = "{auth}", name = "admin" }}
kind = "throws"
establishes = {{ pred = "Admin", args = ["arg:0", "arg:1"] }}
[[guard]]
callee = {{ import = "{auth}", name = "{publisher}" }}
kind = "throws"
establishes = {{ pred = "Admin", args = ["arg:0", "arg:1"] }}
[[implies]]
from = "Admin(p,r)"
to = "Allowed(p,'update',r)"
[[loader]]
callee = {{ import = "{db}", name = "fetch" }}
returns_row = {{ table = "workspaces", key_arg = 0 }}
[[sink]]
{sql}
sql_arg = 0
params_arg = 1
dialect = "{dialect}"
[sink.tables.workspaces]
key = "id"
action_for = {{ UPDATE = "update" }}
[[sink]]
callee = {{ import = "{db}", name = "publish" }}
action = "update"
resource = "arg:0"
"#,
        file = lang.path(),
        dialect = pol.dialect,
    )
}

/// The entry `run` always starts on line 6, so the pins of TS, TSX and
/// Python rows use the same line numbers for the same statement.
pub fn source(lang: Lang, body: &str, extra: &str, sync: bool, store: &str) -> String {
    let (header, indent) = match lang {
        Lang::Py => (
            format!(
                "from docflow.auth import admin, require_publisher\n\
                 from docflow.store.db import execute, fetch, publish, pick\n\
                 from docflow.store import db\n\
                 {store}\n\
                 {}def run(u, ws, wsId, name, body, otherId, flag, doc, x, xs, conn):\n",
                if sync { "" } else { "async " }
            ),
            "    ",
        ),
        _ => (
            "import { admin, requirePublisher } from \"./auth\";\n\
             import * as auth from \"./auth\";\n\
             import { query, fetch, publish, pick, db } from \"./db\";\n\
             import * as store from \"./db\";\n\
             export async function run(u, ws, wsId, name, body, otherId, flag, doc, x, xs, conn) {\n"
                .to_owned(),
            "  ",
        ),
    };
    let mut out = header;
    for line in body.lines() {
        out.push_str(indent);
        out.push_str(line);
        out.push('\n');
    }
    if lang != Lang::Py {
        out.push_str("}\n");
    }
    out.push_str(extra);
    out
}

pub struct Run {
    pub label: String,
    pub lang: Lang,
    pub source: String,
    pub oxc: Option<Report>,
    pub shared: Report,
}

pub fn run(row: &Row, lang: Lang) -> Run {
    let (body, extra) = match lang {
        Lang::Py => row.py.unwrap(),
        _ => row.ts.unwrap(),
    };
    let text = source(lang, body, extra, row.py_sync, row.py_store);
    // The TypeScript route gives no Findings for a `.tsx` file today, so the
    // TSX reference is the same text (no JSX in any row) analyzed as `.ts`.
    // Line and column numbers are unchanged by the file name.
    let reference_lang = if lang == Lang::Tsx { Lang::Ts } else { lang };
    let files = match lang {
        Lang::Py => Default::default(),
        _ => [(
            RepoPath::new(reference_lang.path()).unwrap(),
            FileEntry::new(text.as_str(), Language::TypeScript),
        )]
        .into(),
    };
    let snapshot = Snapshot::new(
        files,
        Default::default(),
        Default::default(),
        PolicySource::new(
            RepoPath::new("policy.toml").unwrap(),
            policy(reference_lang, row.pol).as_str(),
        ),
    );
    let reference = cold::analyze(&snapshot).unwrap();
    let rules = policy(lang, row.pol);
    let path = RepoPath::new(lang.path()).unwrap();
    let parsed = policy::parse(&rules).unwrap();
    let shared = shared::report(
        lang.grammar(),
        &path,
        text.as_bytes(),
        &parsed,
        reference.inputs.clone(),
    )
    .unwrap();
    for f in &shared.obligations {
        assert_eq!(f.task.id, f.task.obligation.id(), "{}", row.name);
        assert_eq!(
            f.task.state,
            f.task.ledger.aggregate(&shared.inputs.digest()).state,
            "{}",
            row.name
        );
    }
    Run {
        label: format!("{} {}", row.name, lang.tag()),
        lang,
        source: text,
        oxc: (lang != Lang::Py).then_some(reference),
        shared,
    }
}

pub fn is_proof(state: &TaskState) -> bool {
    *state == TaskState::Resolved(ResolvedClass::EstablishedUnderModel)
}

pub fn state(state: &TaskState) -> String {
    match state {
        TaskState::Resolved(ResolvedClass::EstablishedUnderModel) => "Proof".to_owned(),
        TaskState::Resolved(class) => format!("{class:?}"),
        TaskState::Unknown(causes) => {
            let set: BTreeSet<_> = causes.iter().map(|c| format!("{c:?}")).collect();
            format!("Unknown{set:?}").replace('"', "")
        }
        other => format!("{other:?}"),
    }
}

fn at(f: &Finding) -> (usize, usize) {
    (f.at.line().get() as usize, f.at.column().get() as usize)
}

pub fn summary(report: &Report) -> String {
    let mut lines: Vec<_> = report
        .obligations
        .iter()
        .map(|f| {
            let (l, c) = at(f);
            (l, c, state(&f.task.state))
        })
        .collect();
    lines.sort();
    lines
        .iter()
        .map(|(l, c, s)| format!("{l}:{c} {s}"))
        .collect::<Vec<_>>()
        .join("; ")
}

/// The line and column where each call whose name is a sink name starts
/// (the receiver included), from the syntax index the shared route reads.
pub fn sink_named_calls(run: &Run) -> Vec<(usize, usize)> {
    let path = RepoPath::new(run.lang.path()).unwrap();
    let lowered = lower::lower(run.lang.grammar(), &path, run.source.as_bytes()).unwrap();
    lowered
        .inventory
        .mapped
        .index
        .calls
        .iter()
        .filter(|c| c.name.as_deref().is_some_and(|n| SINK_NAMES.contains(&n)))
        .map(|c| {
            let before = &run.source.as_bytes()[..c.span.start];
            let line = before.split(|&b| b == b'\n').count();
            let column = before.split(|&b| b == b'\n').next_back().unwrap().len() + 1;
            (line, column)
        })
        .collect()
}

/// Pairs where the shared route is Unknown and Oxc is Resolved; each is
/// strictly more conservative. Keyed by `row LANG line:column`.
pub const MORE_CONSERVATIVE: &[(&str, &str)] = &[
    (
        "owners-gapped TS 7:3",
        "any gap in a function makes the shared export table opaque, so the entry is not matched in this file",
    ),
    (
        "owners-gapped TSX 7:3",
        "any gap in a function makes the shared export table opaque, so the entry is not matched in this file",
    ),
    (
        "L-after-optional-early TS 8:3",
        "the optional call stands between the check and the query, so the shared route is Unknown; Oxc gives a candidate",
    ),
    (
        "L-after-optional-early TSX 8:3",
        "the optional call stands between the check and the query, so the shared route is Unknown; Oxc gives a candidate",
    ),
];

/// Pairs where both routes are Unknown with different cause sets.
pub const CAUSE_DIFFERENCE: &[(&str, &str)] = &[
    (
        "L-finally-early TS 10:5",
        "the finally stands between the check and the query, which costs the proof on the shared route; Oxc gaps the finally",
    ),
    (
        "L-finally-early TSX 10:5",
        "the finally stands between the check and the query, which costs the proof on the shared route; Oxc gaps the finally",
    ),
    (
        "E-optional-sink TS 7:3",
        "the shared route keeps the optional sink call in its IR with no trusted target, so the call also adds OpaqueCall; both routes add UnsupportedConstruct for the optional call",
    ),
    (
        "E-optional-sink TSX 7:3",
        "the shared route keeps the optional sink call in its IR with no trusted target, so the call also adds OpaqueCall; both routes add UnsupportedConstruct for the optional call",
    ),
    (
        "E-optional-callee-store TS 7:3",
        "Oxc adds DynamicCall for the optional callee value. Both routes retain UnsupportedConstruct.",
    ),
    (
        "E-optional-callee-store TSX 7:3",
        "Oxc adds DynamicCall for the optional callee value. Both routes retain UnsupportedConstruct.",
    ),
    (
        "U-template TS 7:3",
        "the shared route gaps a substituted template literal in the entry (Oxc reads it and gives UnresolvedSql)",
    ),
    (
        "U-concat TS 7:3",
        "the shared route gaps string concatenation in the entry (Oxc reads it and gives UnresolvedSql)",
    ),
    (
        "owners TS 13:1",
        "the module body is a gapped owner on the shared route, so its call is unkept (I2) and adds UnsupportedConstruct",
    ),
    (
        "owners-gapped TS 13:1",
        "the module body is a gapped owner on the shared route, so its call is unkept (I2) and adds UnsupportedConstruct",
    ),
    (
        "NC-arrow TS 7:19",
        "Oxc now lowers the arrow's captured read of the outer binding, and the shared route still adds UnsupportedConstruct",
    ),
    (
        "NC-arrow TSX 7:19",
        "Oxc now lowers the arrow's captured read of the outer binding, and the shared route still adds UnsupportedConstruct",
    ),
    (
        "NC-deep TS 8:21",
        "Oxc now lowers the arrow's captured read of the outer binding, and the shared route still adds UnsupportedConstruct",
    ),
    (
        "NC-deep TSX 8:21",
        "Oxc now lowers the arrow's captured read of the outer binding, and the shared route still adds UnsupportedConstruct",
    ),
    (
        "E-new-guard TS 7:3",
        "the shared route gaps the entry at `new`, so every call in it is unkept (I2); Oxc keeps the guard as an opaque call",
    ),
    (
        "U-template TSX 7:3",
        "the shared route gaps a substituted template literal in the entry (Oxc reads it and gives UnresolvedSql)",
    ),
    (
        "U-concat TSX 7:3",
        "the shared route gaps string concatenation in the entry (Oxc reads it and gives UnresolvedSql)",
    ),
    (
        "owners TSX 13:1",
        "the module body is a gapped owner on the shared route, so its call is unkept (I2) and adds UnsupportedConstruct",
    ),
    (
        "owners-gapped TSX 13:1",
        "the module body is a gapped owner on the shared route, so its call is unkept (I2) and adds UnsupportedConstruct",
    ),
    (
        "E-new-guard TSX 7:3",
        "the shared route gaps the entry at `new`, so every call in it is unkept (I2); Oxc keeps the guard as an opaque call",
    ),
];

/// A shared resolution and its Oxc counterpart, including optional calls
/// where both routes now report the same candidate.
pub struct GapEntry {
    pub row: &'static str,
    pub lang: &'static str,
    pub at: &'static str,
    /// The exact shared state the entry must have.
    pub shared: &'static str,
    /// The row with only the gapped construct removed, statement order kept.
    /// Both routes must prove it, so the shared state rests on nothing but
    /// the construct Oxc gaps. Empty for a negative control.
    pub twin: &'static str,
    /// The exact path witness of the shared Finding, as `line:column note`
    /// steps in path order. Empty for a proof. For a candidate it shows the
    /// path on which the fact is missing: through the skipped optional call,
    /// or through the throw that enters the finally.
    pub witness: &'static [&'static str],
    pub reason: &'static str,
}

impl GapEntry {
    pub fn oxc_state(&self) -> &'static str {
        match self.row {
            // MAYBE-CHANGED: "L-after-optional" should be Unknown, because the
            // optional call may have changed `ws` but need not have.
            "E-optional-guard"
            | "E-optional-member-guard"
            | "N-after-optional-wrong-row"
            | "L-after-optional" => "StaticCandidate",
            _ => "Unknown{UnsupportedConstruct}",
        }
    }

    pub fn label(&self) -> String {
        format!("{} {} {}", self.row, self.lang, self.at)
    }
}

const FINALLY: &str = "the row is loaded and checked inside the finally, before the query, so the fact \
     holds on every entry of it; the shared route lowers the finally and Oxc gaps it. The Python twin \
     proves too (10:9).";

const AFTER_OPTIONAL: &str = "the row is loaded and checked after the optional call, and \
     short-circuiting that call skips only the call itself, so the fact holds at the query on both \
     outcomes; Oxc keeps a candidate";
const SKIPPED_GUARD: &str = "the optional guard call has no trusted target (it may be skipped), so \
     the shared route never counts it as a guard and gives a candidate whose path witness ends at \
     the sink with the guard missing; the twin without `?.` proves on both routes";

/// Shared resolves a Finding where Oxc gaps the construct: a proof, or a
/// candidate whose witness runs through the skipped optional guard. Closed
/// list: any other shared proof that Oxc does not give is a stop condition.
pub const SHARED_RESOLVES_OXC_GAP: &[GapEntry] = &[
    GapEntry {
        row: "L-finally",
        lang: "TS",
        at: "10:5",
        shared: "Proof",
        twin: "L-finally-twin",
        witness: &[],
        reason: FINALLY,
    },
    GapEntry {
        row: "L-finally",
        lang: "TSX",
        at: "10:5",
        shared: "Proof",
        twin: "L-finally-twin",
        witness: &[],
        reason: FINALLY,
    },
    GapEntry {
        row: "L-after-optional",
        lang: "TS",
        at: "8:3",
        shared: "Proof",
        twin: "L-after-optional-twin",
        witness: &["6:3 branch true", "8:3 no derivation for ws#1.id@0"],
        reason: AFTER_OPTIONAL,
    },
    GapEntry {
        row: "L-after-optional",
        lang: "TSX",
        at: "8:3",
        shared: "Proof",
        twin: "L-after-optional-twin",
        witness: &["6:3 branch true", "8:3 no derivation for ws#1.id@0"],
        reason: AFTER_OPTIONAL,
    },
    GapEntry {
        row: "E-optional-guard",
        lang: "TS",
        at: "7:3",
        shared: "StaticCandidate",
        twin: "C6",
        witness: &["6:28 branch true", "7:3 no derivation for doc#1"],
        reason: SKIPPED_GUARD,
    },
    GapEntry {
        row: "E-optional-guard",
        lang: "TSX",
        at: "7:3",
        shared: "StaticCandidate",
        twin: "C6",
        witness: &["6:28 branch true", "7:3 no derivation for doc#1"],
        reason: SKIPPED_GUARD,
    },
    GapEntry {
        row: "E-optional-member-guard",
        lang: "TS",
        at: "7:3",
        shared: "StaticCandidate",
        twin: "E-optional-member-guard-twin",
        witness: &["6:28 branch true", "7:3 no derivation for doc#1"],
        reason: SKIPPED_GUARD,
    },
    GapEntry {
        row: "E-optional-member-guard",
        lang: "TSX",
        at: "7:3",
        shared: "StaticCandidate",
        twin: "E-optional-member-guard-twin",
        witness: &["6:28 branch true", "7:3 no derivation for doc#1"],
        reason: SKIPPED_GUARD,
    },
];

const UNGUARDED: &str = "the guard may not run before the query (it can be skipped by a throw or by \
     the optional call), so the shared route gives a candidate, never a proof";
const WRONG_ROW: &str = "the query binds a key the guard never checked";

/// The negative controls of the entries above: shared refutes where Oxc
/// gaps the construct. They pair only as StaticCandidate, never as a proof.
pub const SHARED_REFUTES_OXC_GAP: &[GapEntry] = &[
    GapEntry {
        row: "N-finally-other-check",
        lang: "TS",
        at: "10:5",
        shared: "StaticCandidate",
        twin: "",
        witness: &[
            "7:5 completion normal",
            "6:3 finally enter normal",
            "10:5 no derivation for %t#5.id@0",
        ],
        reason: WRONG_ROW,
    },
    GapEntry {
        row: "N-finally-other-check",
        lang: "TSX",
        at: "10:5",
        shared: "StaticCandidate",
        twin: "",
        witness: &[
            "7:5 completion normal",
            "6:3 finally enter normal",
            "10:5 no derivation for %t#5.id@0",
        ],
        reason: WRONG_ROW,
    },
    GapEntry {
        row: "N-finally-guard-in-try",
        lang: "TS",
        at: "10:5",
        shared: "StaticCandidate",
        twin: "",
        witness: &[
            "7:5 completion unwind",
            "6:3 finally enter throw",
            "10:5 no derivation for ws#0.id@0",
        ],
        reason: UNGUARDED,
    },
    GapEntry {
        row: "N-finally-guard-in-try",
        lang: "TSX",
        at: "10:5",
        shared: "StaticCandidate",
        twin: "",
        witness: &[
            "7:5 completion unwind",
            "6:3 finally enter throw",
            "10:5 no derivation for ws#0.id@0",
        ],
        reason: UNGUARDED,
    },
    GapEntry {
        row: "N-finally-wrong-row",
        lang: "TS",
        at: "10:5",
        shared: "StaticCandidate",
        twin: "",
        witness: &[
            "8:5 completion normal",
            "7:3 finally enter normal",
            "10:5 no derivation for otherId#0",
        ],
        reason: WRONG_ROW,
    },
    GapEntry {
        row: "N-finally-wrong-row",
        lang: "TSX",
        at: "10:5",
        shared: "StaticCandidate",
        twin: "",
        witness: &[
            "8:5 completion normal",
            "7:3 finally enter normal",
            "10:5 no derivation for otherId#0",
        ],
        reason: WRONG_ROW,
    },
    GapEntry {
        row: "N-after-optional-wrong-row",
        lang: "TS",
        at: "8:3",
        shared: "StaticCandidate",
        twin: "",
        witness: &["7:3 branch true", "8:3 no derivation for otherId#0"],
        reason: WRONG_ROW,
    },
    GapEntry {
        row: "N-after-optional-wrong-row",
        lang: "TSX",
        at: "8:3",
        shared: "StaticCandidate",
        twin: "",
        witness: &["7:3 branch true", "8:3 no derivation for otherId#0"],
        reason: WRONG_ROW,
    },
];

/// The gap entry for a pair label, from either list.
pub fn gap_entry(label: &str) -> Option<&'static GapEntry> {
    SHARED_RESOLVES_OXC_GAP
        .iter()
        .chain(SHARED_REFUTES_OXC_GAP)
        .find(|e| e.label() == label)
}

/// The path witness steps of the single Finding of `report` at
/// `line:column`, as `line:column note` strings in path order. Empty when the
/// Finding has no path witness.
pub fn witness_at(report: &Report, location: &str) -> Vec<String> {
    let here: Vec<_> = report
        .obligations
        .iter()
        .filter(|f| {
            let (l, c) = at(f);
            format!("{l}:{c}") == location
        })
        .collect();
    let [f] = here[..] else {
        panic!("{} Findings at {location}", here.len());
    };
    let items: Vec<_> = f.task.ledger.evidence_log().collect();
    let [item] = items[..] else {
        panic!("{} evidence items at {location}", items.len());
    };
    let Some(witness) = &item.body().path_witness else {
        return Vec::new();
    };
    witness
        .steps
        .iter()
        .map(|step| {
            let (line, column) = (step.at.line().get(), step.at.column().get());
            format!("{line}:{column} {}", step.note)
        })
        .collect()
}

/// The states of the Findings of `report` at `line:column`, sorted.
pub fn states_at(report: &Report, location: &str) -> Vec<String> {
    let mut out: Vec<_> = report
        .obligations
        .iter()
        .filter(|f| {
            let (l, c) = at(f);
            format!("{l}:{c}") == location
        })
        .map(|f| state(&f.task.state))
        .collect();
    out.sort();
    out
}

/// Collects every failed check of a test, so one run shows all of them.
#[derive(Default)]
pub struct Check {
    errors: Vec<String>,
    pub proofs: usize,
    pub never: usize,
    /// The MORE_CONSERVATIVE and CAUSE_DIFFERENCE keys that matched an
    /// observed difference, so a run over every row can reject stale keys.
    pub listed: BTreeSet<String>,
}

impl Check {
    pub fn fail(&mut self, message: String) {
        self.errors.push(message);
    }

    pub fn finish(self, test: &str) {
        assert!(
            self.errors.is_empty(),
            "{test}: {} failed checks\n{}",
            self.errors.len(),
            self.errors.join("\n")
        );
    }

    /// Runs every language of `row` and applies every shared check.
    pub fn row(&mut self, row: &Row) -> Vec<Run> {
        let mut runs = Vec::new();
        for lang in row.langs() {
            let run = run(row, lang);
            self.pins(row, &run);
            self.once(row, &run);
            self.expect(row, &run);
            if run.oxc.is_some() {
                self.pair(&run);
            }
            runs.push(run);
        }
        self.twins(row, &runs);
        runs
    }

    /// A Python row has the verdict classes of its TS twin, Finding by
    /// Finding, unless the row states the language difference.
    fn twins(&mut self, row: &Row, runs: &[Run]) {
        let (Some(ts), Some(py)) = (runs.first(), runs.last()) else {
            return;
        };
        if ts.lang != Lang::Ts || py.lang != Lang::Py {
            return;
        }
        let classes = |r: &Report| -> Vec<&'static str> {
            r.obligations
                .iter()
                .map(|f| match &f.task.state {
                    s if is_proof(s) => "Proof",
                    TaskState::Unknown(_) => "Unknown",
                    _ => "Resolved",
                })
                .collect()
        };
        let same = classes(&ts.shared) == classes(&py.shared);
        if same == !row.py_differs.is_empty() {
            self.fail(format!(
                "TWIN {}: TS {:?} PY {:?} (stated difference: {:?})",
                row.name,
                classes(&ts.shared),
                classes(&py.shared),
                row.py_differs
            ));
        }
    }

    fn pins(&mut self, row: &Row, run: &Run) {
        let shared = summary(&run.shared);
        match &run.oxc {
            Some(oxc) => {
                let oxc = summary(oxc);
                eprintln!("ROW {} oxc=[{oxc}] shared=[{shared}]", run.label);
                if oxc != row.oxc {
                    self.fail(format!(
                        "PIN {} oxc=\"{oxc}\" (pinned \"{}\")",
                        run.label, row.oxc
                    ));
                }
            }
            None => {
                eprintln!("ROW {} shared=[{shared}]", run.label);
                if shared != row.py_pin {
                    self.fail(format!(
                        "PIN {} py=\"{shared}\" (pinned \"{}\")",
                        run.label, row.py_pin
                    ));
                }
            }
        }
    }

    /// I1, I2, I3: each call named like a sink yields exactly one shared
    /// Finding at its location, or one unmodeled-sink entry (I4).
    fn once(&mut self, row: &Row, run: &Run) {
        for (line, column) in sink_named_calls(run) {
            let findings = run
                .shared
                .obligations
                .iter()
                .filter(|f| at(f) == (line, column))
                .count();
            let unmodeled = run
                .shared
                .coverage
                .unmodeled_sinks
                .iter()
                .filter(|u| {
                    (u.at.line().get() as usize, u.at.column().get() as usize) == (line, column)
                })
                .count();
            if findings + unmodeled != row.per_sink {
                self.fail(format!(
                    "ONCE {} {line}:{column}: {findings} Findings and {unmodeled} unmodeled",
                    run.label
                ));
            }
        }
    }

    fn expect(&mut self, row: &Row, run: &Run) {
        let mut reports = vec![("shared", &run.shared)];
        if let Some(oxc) = &run.oxc {
            reports.insert(0, ("oxc", oxc));
        }
        for (route, report) in reports {
            for f in &report.obligations {
                let (l, c) = at(f);
                match row.expect {
                    Expect::Proof if !is_proof(&f.task.state) => self.fail(format!(
                        "CONTROL {} {route} {l}:{c} {}",
                        run.label,
                        state(&f.task.state)
                    )),
                    Expect::Never if is_proof(&f.task.state) => {
                        self.fail(format!("FALSE PROOF {} {route} {l}:{c}", run.label))
                    }
                    _ => {}
                }
            }
            if row.expect == Expect::Proof && report.obligations.is_empty() {
                self.fail(format!("CONTROL {} {route}: no Finding", run.label));
            }
        }
        match row.expect {
            Expect::Proof => self.proofs += 1,
            Expect::Never => self.never += 1,
            Expect::Pinned => {}
        }
    }

    /// I5: each Oxc Finding has a shared Finding at the same place with the
    /// same state, or the pair is listed. Shared-only Findings are printed and
    /// must be Unknown.
    fn pair(&mut self, run: &Run) {
        let oxc = run.oxc.as_ref().unwrap();
        for f in &oxc.obligations {
            let (l, c) = at(f);
            let label = format!("{} {l}:{c}", run.label);
            let here: Vec<_> = run
                .shared
                .obligations
                .iter()
                .filter(|g| at(g) == (l, c))
                .collect();
            let [g] = here[..] else {
                self.fail(format!("I5 {label}: {} shared Findings", here.len()));
                continue;
            };
            let (want, got) = (&f.task.state, &g.task.state);
            if state(want) == state(got) {
                continue;
            }
            if let Some(entry) = gap_entry(&label) {
                let expected = entry.oxc_state();
                if state(want) != expected || state(got) != entry.shared {
                    self.fail(format!(
                        "GAP {label}: Oxc {} shared {} (the entry needs Oxc {expected}, shared {})",
                        state(want),
                        state(got),
                        entry.shared
                    ));
                }
                continue;
            }
            if is_proof(got) {
                self.fail(format!("STOP {label}: shared proves, Oxc {}", state(want)));
                continue;
            }
            let listed = |list: &[(&str, &str)]| list.iter().any(|(key, _)| *key == label);
            let ok = match (want, got) {
                (TaskState::Resolved(_), TaskState::Unknown(_)) => listed(MORE_CONSERVATIVE),
                (TaskState::Unknown(_), TaskState::Unknown(_)) => listed(CAUSE_DIFFERENCE),
                _ => false,
            };
            if ok {
                self.listed.insert(label.clone());
            }
            if !ok {
                self.fail(format!(
                    "I5 {label}: Oxc {} shared {} (not listed)",
                    state(want),
                    state(got)
                ));
            }
        }
        for g in &run.shared.obligations {
            if oxc.obligations.iter().any(|f| at(f) == at(g)) {
                continue;
            }
            let (l, c) = at(g);
            eprintln!("SHARED ONLY {} {l}:{c} {}", run.label, state(&g.task.state));
            if !matches!(g.task.state, TaskState::Unknown(_)) {
                self.fail(format!(
                    "SHARED ONLY {} {l}:{c} is {}",
                    run.label,
                    state(&g.task.state)
                ));
            }
        }
    }
}

/// The shared Finding at `line`, which must be the only one there.
pub fn shared_at(run: &Run, line: usize) -> Vec<&Finding> {
    run.shared
        .obligations
        .iter()
        .filter(|f| at(f).0 == line)
        .collect()
}

pub fn has_cause(f: &Finding, cause: Cause) -> bool {
    matches!(&f.task.state, TaskState::Unknown(c) if c.contains(&cause))
}

pub fn serialized(run: &Run) -> String {
    to_compact_string(&run.shared)
}

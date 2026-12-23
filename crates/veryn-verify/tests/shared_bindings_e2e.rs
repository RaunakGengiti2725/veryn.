//! Inert TypeScript, TSX and Python inputs, lowered but never executed. Each
//! TS and TSX row runs the TypeScript route first (the reference) and the
//! shared route second; the shared route must match it or be strictly more
//! conservative (see `harness::MORE_CONSERVATIVE` and `CAUSE_DIFFERENCE`).
#[path = "shared_bindings_e2e/harness.rs"]
mod harness;

use harness::{Check, Expect::*, POSTGRES, POSTGRES_DB, Row, SQLITE, SQLITE_DB};
use veryn_core::{evidence::UnknownCause as Cause, task::TaskState};

const CONTROLS: &[Row] = &[
    Row::new("C1", POSTGRES, Proof)
        .ts(
            "admin(u, ws.id);\nquery(\"UPDATE workspaces SET name=$1 WHERE id=$2\", [name, ws.id]);",
            "7:3 Proof",
        )
        .py(
            "admin(u, ws.id)\nexecute(\"UPDATE workspaces SET name=$1 WHERE id=$2\", (name, ws.id))",
            "7:5 Proof",
        ),
    Row::new("C2", SQLITE, Proof)
        .ts(
            "admin(u, ws.id);\nquery(\"UPDATE workspaces SET name=? WHERE id=?\", [name, ws.id]);",
            "7:3 Proof",
        )
        .py(
            "admin(u, ws.id)\nexecute(\"UPDATE workspaces SET name=? WHERE id=?\", (name, ws.id))",
            "7:5 Proof",
        ),
    Row::new("C3", POSTGRES, Proof)
        .ts(
            "admin(u, wsId);\nquery(\"UPDATE workspaces SET name='n' WHERE id=$1\", [wsId]);",
            "7:3 Proof",
        )
        .py(
            "admin(u, wsId)\nexecute(\"UPDATE workspaces SET name='n' WHERE id=$1\", (wsId,))",
            "7:5 Proof",
        ),
    Row::new("C4", SQLITE, Proof)
        .ts(
            "ws = await fetch(wsId);\nadmin(u, wsId);\nquery(\"UPDATE workspaces SET name=? WHERE id=?\", [name, ws.id]);",
            "8:3 Proof",
        )
        .py(
            "ws = await fetch(wsId)\nadmin(u, wsId)\nexecute(\"UPDATE workspaces SET name=? WHERE id=?\", (name, ws.id))",
            "8:5 Proof",
        ),
    // The price: the load is a call between the check and the write.
    Row::new("C4-check-first", SQLITE, Pinned)
        .ts(
            "admin(u, wsId);\nws = await fetch(wsId);\nquery(\"UPDATE workspaces SET name=? WHERE id=?\", [name, ws.id]);",
            "8:3 Unknown{MayMutation}",
        )
        .py(
            "admin(u, wsId)\nws = await fetch(wsId)\nexecute(\"UPDATE workspaces SET name=? WHERE id=?\", (name, ws.id))",
            "8:5 Unknown{MayMutation}",
        ),
    // The check is about another key than the load.
    Row::new("C4-other", SQLITE, Never)
        .ts(
            "ws = await fetch(otherId);\nadmin(u, wsId);\nquery(\"UPDATE workspaces SET name=? WHERE id=?\", [name, ws.id]);",
            "8:3 StaticCandidate",
        )
        .py(
            "ws = await fetch(otherId)\nadmin(u, wsId)\nexecute(\"UPDATE workspaces SET name=? WHERE id=?\", (name, ws.id))",
            "8:5 StaticCandidate",
        ),
    // C5: Python sqlite through an imported function, tuple and list params.
    // Its TypeScript twin is C2.
    Row::new("C5", SQLITE, Proof).py(
        "admin(u, ws.id)\nexecute(\"UPDATE workspaces SET name = ? WHERE id = ?\", (name, ws.id))",
        "7:5 Proof",
    ),
    Row::new("C5-list", SQLITE, Proof).py(
        "admin(u, ws.id)\nexecute(\"UPDATE workspaces SET name = ? WHERE id = ?\", [name, ws.id])",
        "7:5 Proof",
    ),
    Row::new("C6", SQLITE, Proof)
        .ts(
            "doc = await fetch(wsId); requirePublisher(u, doc);\npublish(doc);",
            "7:3 Proof",
        )
        .py(
            "doc = await fetch(wsId); require_publisher(u, doc)\npublish(doc)",
            "7:5 Proof",
        ),
    Row::new("C6-other", SQLITE, Never)
        .ts(
            "doc = await fetch(wsId); requirePublisher(u, ws);\npublish(doc);",
            "7:3 StaticCandidate",
        )
        .py(
            "doc = await fetch(wsId); require_publisher(u, ws)\npublish(doc)",
            "7:5 StaticCandidate",
        ),
];

const RECEIVERS: &[Row] = &[
    // N10: a local receiver that no import-keyed rule can match.
    Row::new("N10", SQLITE, Never)
        .ts(
            "admin(u, ws.id);\nconst cursor = conn.cursor();\ncursor.query(\"UPDATE workspaces SET name=? WHERE id=?\", [name, ws.id]);",
            "",
        )
        .py(
            "admin(u, ws.id)\ncursor = conn.cursor()\ncursor.execute(\"UPDATE workspaces SET name = ? WHERE id = ?\", (name, ws.id))",
            "8:5 Unknown{OpaqueCall}",
        ),
    // An imported `db` object whose method the function rule does not name.
    // An ES named import binds an export, never a module, so `db.query` is not
    // the `./db` function `query`: both routes resolve it to an import that no
    // rule names, and neither reports it (pinned, equal to Oxc).
    Row::new("N10-db", SQLITE, Never).per_sink(0).ts(
        "admin(u, ws.id);\ndb.query(\"UPDATE workspaces SET name=? WHERE id=?\", [name, ws.id]);",
        "",
    ),
    // Python `from docflow.store import db` binds the submodule
    // `docflow.store.db` unless a package attribute shadows it, so `db.execute`
    // may be the rule's function. I3-alias reports it as Unknown, never proven.
    Row::new("N10-db-py", SQLITE, Never).py(
        "admin(u, ws.id)\ndb.execute(\"UPDATE workspaces SET name = ? WHERE id = ?\", (name, ws.id))",
        "7:5 Unknown{OpaqueCall}",
    ),
    // The same function with the module boundary one segment higher.
    Row::new("N10-db-py-pkg", SQLITE, Never)
        .py_store("from docflow import store")
        .py(
            "admin(u, ws.id)\nstore.db.execute(\"UPDATE workspaces SET name = ? WHERE id = ?\", (name, ws.id))",
            "7:5 Unknown{OpaqueCall}",
        ),
    // A method rule (`docflow.store` `db`, method `execute`) reached through
    // the package: the same dotted path, so the same Unknown.
    Row::new("N10-db-py-pkg-method", SQLITE_DB, Never)
        .py_store("from docflow import store")
        .py(
            "admin(u, ws.id)\nstore.db.execute(\"UPDATE workspaces SET name = ? WHERE id = ?\", (name, ws.id))",
            "7:5 Unknown{OpaqueCall}",
        ),
    // Module imports (D463). Each form lowers to the callee
    // Import{docflow, store, [db, execute]}, never the rule's exact import,
    // so without I3-alias each would be silent. The last form names the
    // rule's function exactly, yet stays Unknown: the shared route has no
    // exact match for it.
    Row::new("N10-db-py-mod", SQLITE, Never)
        .py_store("import docflow.store")
        .py(
            "admin(u, ws.id)\ndocflow.store.db.execute(\"UPDATE workspaces SET name = ? WHERE id = ?\", (name, ws.id))",
            "7:5 Unknown{OpaqueCall}",
        ),
    Row::new("N10-db-py-top", SQLITE, Never)
        .py_store("import docflow")
        .py(
            "admin(u, ws.id)\ndocflow.store.db.execute(\"UPDATE workspaces SET name = ? WHERE id = ?\", (name, ws.id))",
            "7:5 Unknown{OpaqueCall}",
        ),
    Row::new("N10-db-py-full", SQLITE, Never)
        .py_store("import docflow.store.db")
        .py(
            "admin(u, ws.id)\ndocflow.store.db.execute(\"UPDATE workspaces SET name = ? WHERE id = ?\", (name, ws.id))",
            "7:5 Unknown{OpaqueCall}",
        ),
    // Negative: another function of the same module. No rule names it.
    Row::new("N10-db-py-other", SQLITE, Never).per_sink(0).py(
        "admin(u, ws.id)\ndb.executemany(\"UPDATE workspaces SET name = ? WHERE id = ?\", (name, ws.id))",
        "",
    ),
    // Negative: the last segment is the rule's name but the dotted path
    // (`docflow.store.db.cursor.execute`) is not the rule's, so the alias rule
    // must not match it on the last segment alone.
    Row::new("N10-db-py-other-member", SQLITE, Never).per_sink(0).py(
        "admin(u, ws.id)\ndb.cursor.execute(\"UPDATE workspaces SET name = ? WHERE id = ?\", (name, ws.id))",
        "",
    ),
];

const LOADERS: &[Row] = &[
    Row::new("N5", SQLITE, Never).ts(
        "admin(u, wsId);\nconst w = fetch(wsId);\nquery(\"UPDATE workspaces SET name=? WHERE id=?\", [name, w.id]);",
        "8:3 StaticCandidate",
    ),
    // A plain `def` calls the loader without await: no equality (D440(s)).
    Row::new("N5-def", SQLITE, Never)
        .py(
            "admin(u, wsId)\nw = fetch(wsId)\nexecute(\"UPDATE workspaces SET name=? WHERE id=?\", (name, w.id))",
            "8:5 StaticCandidate",
        )
        .sync(),
    // A binding-free `except Exception:` lowers as the builtin handler, so
    // the Python entry has IR and the sink matches the TS state.
    Row::new("N6", SQLITE, Never)
        .ts(
            "admin(u, wsId);\nlet w = ws;\ntry {\n  w = await fetch(wsId);\n} catch (e) {\n  query(\"UPDATE workspaces SET name=? WHERE id=?\", [name, w.id]);\n}",
            "11:5 StaticCandidate",
        )
        .py(
            "admin(u, wsId)\nw = ws\ntry:\n    w = await fetch(wsId)\nexcept Exception:\n    execute(\"UPDATE workspaces SET name=? WHERE id=?\", (name, w.id))",
            "11:9 StaticCandidate",
        ),
];

const REBINDING: &[Row] = &[
    Row::new("N3", SQLITE, Never)
        .ts(
            "admin(u, wsId);\nws = await fetch(wsId);\nws = pick();\nquery(\"UPDATE workspaces SET name=? WHERE id=?\", [name, ws.id]);",
            "9:3 StaticCandidate",
        )
        .py(
            "admin(u, wsId)\nws = await fetch(wsId)\nws = pick()\nexecute(\"UPDATE workspaces SET name=? WHERE id=?\", (name, ws.id))",
            "9:5 StaticCandidate",
        ),
    Row::new("N4", SQLITE, Never)
        .ts(
            "admin(u, wsId);\nwsId = otherId;\nquery(\"UPDATE workspaces SET name=? WHERE id=?\", [name, wsId]);",
            "8:3 StaticCandidate",
        )
        .py(
            "admin(u, wsId)\nwsId = otherId\nexecute(\"UPDATE workspaces SET name=? WHERE id=?\", (name, wsId))",
            "8:5 StaticCandidate",
        ),
    // The saved original keeps its equality after the rebind.
    Row::new("saved", SQLITE, Pinned)
        .ts(
            "ws = await fetch(wsId);\nadmin(u, wsId);\nconst saved = ws;\nws = otherId;\nquery(\"UPDATE workspaces SET name=? WHERE id=?\", [name, saved.id]);",
            "10:3 Proof",
        )
        .py(
            "ws = await fetch(wsId)\nadmin(u, wsId)\nsaved = ws\nws = otherId\nexecute(\"UPDATE workspaces SET name=? WHERE id=?\", (name, saved.id))",
            "10:5 Proof",
        ),
    // The rebound name does not.
    Row::new("saved-new", SQLITE, Never)
        .ts(
            "ws = await fetch(wsId);\nadmin(u, wsId);\nconst saved = ws;\nws = otherId;\nquery(\"UPDATE workspaces SET name=? WHERE id=?\", [name, ws.id]);",
            "10:3 StaticCandidate",
        )
        .py(
            "ws = await fetch(wsId)\nadmin(u, wsId)\nsaved = ws\nws = otherId\nexecute(\"UPDATE workspaces SET name=? WHERE id=?\", (name, ws.id))",
            "10:5 StaticCandidate",
        ),
    // The price: `pick` is a call between the check and the write.
    Row::new("saved-call", SQLITE, Pinned)
        .ts(
            "ws = await fetch(wsId);\nadmin(u, wsId);\nconst saved = ws;\nws = pick();\nquery(\"UPDATE workspaces SET name=? WHERE id=?\", [name, saved.id]);",
            "10:3 Unknown{MayMutation}",
        )
        .py(
            "ws = await fetch(wsId)\nadmin(u, wsId)\nsaved = ws\nws = pick()\nexecute(\"UPDATE workspaces SET name=? WHERE id=?\", (name, saved.id))",
            "10:5 Unknown{MayMutation}",
        ),
];

const WRONG_ROW: &[Row] = &[
    Row::new("N1", SQLITE, Never)
        .ts(
            "admin(u, ws.id);\nquery(\"UPDATE workspaces SET name=? WHERE id=?\", [name, body.targetId]);",
            "7:3 StaticCandidate",
        )
        .py(
            "admin(u, ws.id)\nexecute(\"UPDATE workspaces SET name=? WHERE id=?\", (name, body.targetId))",
            "7:5 StaticCandidate",
        ),
    Row::new("N2", SQLITE, Never)
        .ts(
            "admin(u, wsId);\nconst other = await fetch(otherId);\nquery(\"UPDATE workspaces SET name=? WHERE id=?\", [name, other.id]);",
            "8:3 StaticCandidate",
        )
        .py(
            "admin(u, wsId)\nother = await fetch(otherId)\nexecute(\"UPDATE workspaces SET name=? WHERE id=?\", (name, other.id))",
            "8:5 StaticCandidate",
        ),
    Row::new("N8", POSTGRES, Never)
        .ts(
            "admin(u, ws.id);\nquery(\"UPDATE workspaces SET name=$1 WHERE id=$2\", [ws.id, name]);",
            "7:3 StaticCandidate",
        )
        .py(
            "admin(u, ws.id)\nexecute(\"UPDATE workspaces SET name=$1 WHERE id=$2\", (ws.id, name))",
            "7:5 StaticCandidate",
        ),
];

const JOINS: &[Row] = &[
    Row::new("N7", SQLITE, Never)
        .ts(
            "admin(u, wsId);\nif (flag) {\n  ws = await fetch(wsId);\n} else {\n  ws = pick();\n}\nquery(\"UPDATE workspaces SET name=? WHERE id=?\", [name, ws.id]);",
            "12:3 StaticCandidate",
        )
        .py(
            "admin(u, wsId)\nif flag:\n    ws = await fetch(wsId)\nelse:\n    ws = pick()\nexecute(\"UPDATE workspaces SET name=? WHERE id=?\", (name, ws.id))",
            "11:5 Unknown{UnsupportedConstruct}",
        )
        .py_differs("Python rebinding a name inside an if arm gaps the entry, which also makes the export table opaque, so the sink is Unknown"),
    Row::new("both-arms", SQLITE, Pinned)
        .ts(
            "admin(u, wsId);\nif (flag) {\n  ws = await fetch(wsId);\n} else {\n  ws = await fetch(wsId);\n}\nquery(\"UPDATE workspaces SET name=? WHERE id=?\", [name, ws.id]);",
            "12:3 StaticCandidate",
        )
        .py(
            "admin(u, wsId)\nif flag:\n    ws = await fetch(wsId)\nelse:\n    ws = await fetch(wsId)\nexecute(\"UPDATE workspaces SET name=? WHERE id=?\", (name, ws.id))",
            "11:5 Unknown{UnsupportedConstruct}",
        )
        .py_differs("Python rebinding a name inside an if arm gaps the entry, which also makes the export table opaque, so the sink is Unknown"),
];

const UNSUPPORTED: &[Row] = &[
    Row::new("U-template", SQLITE, Never).ts(
        "admin(u, ws.id);\nquery(`UPDATE workspaces SET name=? WHERE id=${x}`, [name]);",
        "7:3 Unknown{UnresolvedSql}",
    ),
    Row::new("U-fstring", SQLITE, Never).py(
        "admin(u, ws.id)\nexecute(f\"UPDATE workspaces SET name=? WHERE id={x}\", (name,))",
        "7:5 Unknown{UnsupportedConstruct}",
    ),
    Row::new("U-concat", SQLITE, Never)
        .ts(
            "admin(u, ws.id);\nquery(\"UPDATE workspaces SET name=? \" + \"WHERE id=?\", [name, ws.id]);",
            "7:3 Unknown{UnresolvedSql}",
        )
        .py(
            "admin(u, ws.id)\nexecute(\"UPDATE workspaces SET name=? \" + \"WHERE id=?\", (name, ws.id))",
            "7:5 Unknown{UnsupportedConstruct}",
        ),
    Row::new("U-variable", SQLITE, Never)
        .ts(
            "admin(u, ws.id);\nconst ps = [name, ws.id];\nquery(\"UPDATE workspaces SET name=? WHERE id=?\", ps);",
            "8:3 Unknown{UnboundResource}",
        )
        .py(
            "admin(u, ws.id)\nps = (name, ws.id)\nexecute(\"UPDATE workspaces SET name=? WHERE id=?\", ps)",
            "8:5 Unknown{UnboundResource}",
        ),
    Row::new("U-count", SQLITE, Never)
        .ts(
            "admin(u, ws.id);\nquery(\"UPDATE workspaces SET name=? WHERE id=?\", [ws.id]);",
            "7:3 Unknown{UnsupportedSql}",
        )
        .py(
            "admin(u, ws.id)\nexecute(\"UPDATE workspaces SET name=? WHERE id=?\", (ws.id,))",
            "7:5 Unknown{UnsupportedSql}",
        ),
    Row::new("U-missing", POSTGRES, Never)
        .ts(
            "admin(u, ws.id);\nquery(\"UPDATE workspaces SET name=$1 WHERE id=$3\", [name, ws.id]);",
            "7:3 Unknown{UnsupportedSql}",
        )
        .py(
            "admin(u, ws.id)\nexecute(\"UPDATE workspaces SET name=$1 WHERE id=$3\", (name, ws.id))",
            "7:5 Unknown{UnsupportedSql}",
        ),
    Row::new("U-keyword", SQLITE, Never).py(
        "admin(u, ws.id)\nexecute(\"UPDATE workspaces SET name=? WHERE id=?\", params=(name, ws.id))",
        "7:5 Unknown{UnsupportedConstruct}",
    ),
    // An unlisted table: an unmodeled sink, no obligation (I4).
    Row::new("U-table", SQLITE, Never)
        .ts(
            "admin(u, ws.id);\nquery(\"UPDATE other SET name=? WHERE id=?\", [name, ws.id]);",
            "",
        )
        .py(
            "admin(u, ws.id)\nexecute(\"UPDATE other SET name=? WHERE id=?\", (name, ws.id))",
            "",
        ),
];

const NESTED: &[Row] = &[
    Row::new("NC-arrow", SQLITE, Never)
        .ts(
            "requirePublisher(u, doc);\nconst f = () => publish(doc);\nf();",
            "7:19 Unknown{InterproceduralNotSupported}",
        )
        .py("require_publisher(u, doc)\nf = lambda: publish(doc)\nf()", "7:17 Unknown{InterproceduralNotSupported, UnsupportedConstruct}"),
    Row::new("NC-param", SQLITE, Never)
        .ts(
            "requirePublisher(u, doc);\nconst f = (d) => publish(d);\nf(doc);",
            "7:20 Unknown{InterproceduralNotSupported}",
        )
        // A nested Python def is a gapped owner on the shared route (its call
        // is unkept, I2), so UnsupportedConstruct joins the causes.
        .py(
            "require_publisher(u, doc)\ndef f(d):\n    publish(d)\nf(doc)",
            "8:9 Unknown{InterproceduralNotSupported, UnsupportedConstruct}",
        ),
    Row::new("NC-def", SQLITE, Never).py(
        "require_publisher(u, doc)\ndef f():\n    publish(doc)\nf()",
        "8:9 Unknown{InterproceduralNotSupported, UnsupportedConstruct}",
    ),
    Row::new("NC-deep", SQLITE, Never)
        .ts(
            "requirePublisher(u, doc);\nconst f = () => {\n  const g = () => publish(doc);\n  g();\n};\nf();",
            "8:21 Unknown{InterproceduralNotSupported}",
        )
        .py(
            "require_publisher(u, doc)\ndef f():\n    def g():\n        publish(doc)\n    g()\nf()",
            "9:13 Unknown{InterproceduralNotSupported, UnsupportedConstruct}",
        ),
];

const OWNERS: &[Row] = &[
    Row::new("owners", SQLITE, Pinned)
    .ts_with(
        "doc = await fetch(wsId); requirePublisher(u, doc);\npublish(doc);\nx.publish(doc);",
        "export function other(d) {\n  publish(d);\n}\npublish(doc);\n",
        "7:3 Proof; 11:3 Unknown{InterproceduralNotSupported}; 13:1 Unknown{InterproceduralNotSupported}",
    )
    .py_with(
        "doc = await fetch(wsId); require_publisher(u, doc)\npublish(doc)\nx.publish(doc)",
        "def other(d):\n    publish(d)\npublish(doc)\n",
        "7:5 Proof; 8:5 Unknown{OpaqueCall}; 10:5 Unknown{InterproceduralNotSupported}; 11:1 Unknown{InterproceduralNotSupported, UnsupportedConstruct}",
    ),
    // A gapped owner. Any gap in a function makes the shared export table
    // opaque, so the entry is not matched in this file (MORE_CONSERVATIVE).
    // SH-TAINT B: the Python comprehension gap is confined to its owner
    // `gapped` (reach Owner), so it stops only that function and the entry
    // proves as in the ungapped row; the TS generator expression still
    // leaves every TS sink Unknown.
    Row::new("owners-gapped", SQLITE, Pinned)
        .ts_with(
            "doc = await fetch(wsId); requirePublisher(u, doc);\npublish(doc);\nx.publish(doc);",
            "export function other(d) {\n  publish(d);\n}\npublish(doc);\nfunction gapped(d) {\n  const g = function* () { yield d; };\n  publish(d);\n}\n",
            "7:3 Proof; 11:3 Unknown{InterproceduralNotSupported}; 13:1 Unknown{InterproceduralNotSupported}; 16:3 Unknown{InterproceduralNotSupported}",
        )
        .py_with(
            "doc = await fetch(wsId); require_publisher(u, doc)\npublish(doc)\nx.publish(doc)",
            "def other(d):\n    publish(d)\npublish(doc)\ndef gapped(d):\n    ys = [y for y in d]\n    publish(d)\n",
            "7:5 Proof; 8:5 Unknown{OpaqueCall}; 10:5 Unknown{InterproceduralNotSupported}; 11:1 Unknown{InterproceduralNotSupported, UnsupportedConstruct}; 14:5 Unknown{InterproceduralNotSupported, UnsupportedConstruct}",
        )
        .py_differs("a Python comprehension gap is confined to its own function, so the guarded entry still proves; the TS generator expression leaves the entry Unknown"),
];

const METHODS: &[Row] = &[
    Row::new("M-ts", POSTGRES_DB, Pinned).ts(
        "admin(u, ws.id);\ndb.query(\"UPDATE workspaces SET name=$1 WHERE id=$2\", [name, ws.id]);",
        "7:3 Proof",
    ),
    Row::new("M-py", SQLITE_DB, Pinned).py(
        "admin(u, ws.id)\ndb.execute(\"UPDATE workspaces SET name = ? WHERE id = ?\", (name, ws.id))",
        "7:5 Proof",
    ),
];

const OPTIONAL: &[Row] = &[
    Row::new("E-optional-guard", SQLITE, Pinned).ts(
        "doc = await fetch(wsId); requirePublisher?.(u, doc);\npublish(doc);",
        "7:3 StaticCandidate",
    ),
    Row::new("E-optional-member-guard", SQLITE, Pinned).ts(
        "doc = await fetch(wsId); auth?.requirePublisher(u, doc);\npublish(doc);",
        "7:3 StaticCandidate",
    ),
    Row::new("E-new-guard", SQLITE, Pinned).ts(
        "doc = await fetch(wsId); new requirePublisher(u, doc);\npublish(doc);",
        "7:3 Unknown{OpaqueCall}",
    ),
    Row::new("E-optional-sink", SQLITE, Pinned).ts(
        "doc = await fetch(wsId); requirePublisher(u, doc);\npublish?.(doc);",
        "7:3 Unknown{DynamicCall, UnsupportedConstruct}",
    ),
    Row::new("E-new-sink", SQLITE, Pinned).ts(
        "doc = await fetch(wsId); requirePublisher(u, doc);\nnew publish(doc);",
        "",
    ),
    // `auth` names the guard module, so this callee is no sink on either
    // route; the `store` twin names the sink module.
    Row::new("E-optional-callee", SQLITE, Pinned).ts(
        "doc = await fetch(wsId); requirePublisher(u, doc);\n(auth?.publish)(doc);",
        "",
    ),
    Row::new("E-optional-callee-store", SQLITE, Pinned).ts(
        "doc = await fetch(wsId); requirePublisher(u, doc);\n(store?.publish)(doc);",
        "7:3 Unknown{DynamicCall, UnsupportedConstruct}",
    ),
];

const LITERALS: &[Row] = &[
    // Loaded and checked inside the finally.
    Row::new("L-finally", SQLITE, Pinned)
        .ts("try {\n  x = 1;\n} finally {\n  ws = await fetch(wsId); admin(u, wsId);\n  query(\"UPDATE workspaces SET name=? WHERE id=?\", [name, ws.id]);\n}", "10:5 Unknown{UnsupportedConstruct}")
        .py("try:\n    x = 1\nfinally:\n    ws = await fetch(wsId); admin(u, wsId)\n    execute(\"UPDATE workspaces SET name=? WHERE id=?\", (name, ws.id))", "10:9 Proof"),
    Row::new("N-finally-other-check", SQLITE, Never)
        .ts("try {\n  pick();\n} finally {\n  ws = await fetch(wsId); admin(u, otherId);\n  query(\"UPDATE workspaces SET name=? WHERE id=?\", [name, ws.id]);\n}", "10:5 Unknown{UnsupportedConstruct}")
        .py("try:\n    pick()\nfinally:\n    ws = await fetch(wsId); admin(u, otherId)\n    execute(\"UPDATE workspaces SET name=? WHERE id=?\", (name, ws.id))", "10:9 StaticCandidate"),
    // The price: the finally stands between the check and the statement.
    Row::new("L-finally-early", SQLITE, Pinned)
        .ts(
            "admin(u, ws.id);\ntry {\n  pick();\n} finally {\n  query(\"UPDATE workspaces SET name=? WHERE id=?\", [name, ws.id]);\n}",
            "10:5 Unknown{UnsupportedConstruct}",
        )
        .py(
            "admin(u, ws.id)\ntry:\n    pick()\nfinally:\n    execute(\"UPDATE workspaces SET name=? WHERE id=?\", (name, ws.id))",
            "10:9 Unknown{MayMutation}",
        ),
    // Loaded and checked after the optional call.
    Row::new("L-after-optional", SQLITE, Pinned)
        .ts("requirePublisher?.(u, doc);\nws = await fetch(wsId); admin(u, wsId);\nquery(\"UPDATE workspaces SET name=? WHERE id=?\", [name, ws.id]);", "8:3 StaticCandidate"),
    // MAYBE-CHANGED: the optional call was given `u` and `doc`, which may reach
    // `ws`. The change is only possible, so Unknown would be the honest class.
    // The candidate is a false alarm, never a false proof. The shared route says Unknown.
    Row::new("L-after-optional-early", SQLITE, Pinned).ts(
        "admin(u, ws.id);\nrequirePublisher?.(u, doc);\nquery(\"UPDATE workspaces SET name=? WHERE id=?\", [name, ws.id]);",
        "8:3 StaticCandidate",
    ),
    // The construct-free twins of the SHARED_RESOLVES_OXC_GAP entries: the
    // same source with only the construct Oxc gaps removed. Both routes must
    // prove them, so a listed shared proof rests on nothing but that construct.
    Row::new("L-finally-twin", SQLITE, Proof)
        .ts("x = 1;\nws = await fetch(wsId); admin(u, wsId);\nquery(\"UPDATE workspaces SET name=? WHERE id=?\", [name, ws.id]);", "8:3 Proof")
        .py("x = 1\nws = await fetch(wsId); admin(u, wsId)\nexecute(\"UPDATE workspaces SET name=? WHERE id=?\", (name, ws.id))", "8:5 Proof"),
    Row::new("L-after-optional-twin", SQLITE, Proof)
        .ts("requirePublisher(u, doc);\nws = await fetch(wsId); admin(u, wsId);\nquery(\"UPDATE workspaces SET name=? WHERE id=?\", [name, ws.id]);", "8:3 Proof"),
    Row::new("E-optional-member-guard-twin", SQLITE, Proof)
        .ts(
            "doc = await fetch(wsId); auth.requirePublisher(u, doc);\npublish(doc);",
            "7:3 Proof",
        ),
    // Negative controls for the listed entries. None may prove on shared.
    // If `pick()` throws, the finally runs the query before the guard ran.
    Row::new("N-finally-guard-in-try", SQLITE, Never)
        .ts(
            "try {\n  pick();\n  admin(u, ws.id);\n} finally {\n  query(\"UPDATE workspaces SET name=? WHERE id=?\", [name, ws.id]);\n}",
            "10:5 Unknown{UnsupportedConstruct}",
        )
        .py(
            "try:\n    pick()\n    admin(u, ws.id)\nfinally:\n    execute(\"UPDATE workspaces SET name=? WHERE id=?\", (name, ws.id))",
            "10:9 StaticCandidate",
        ),
    // The guarded key is `ws.id`; the finally query binds `otherId`.
    Row::new("N-finally-wrong-row", SQLITE, Never)
        .ts(
            "admin(u, ws.id);\ntry {\n  pick();\n} finally {\n  query(\"UPDATE workspaces SET name=? WHERE id=?\", [name, otherId]);\n}",
            "10:5 Unknown{UnsupportedConstruct}",
        )
        .py(
            "admin(u, ws.id)\ntry:\n    pick()\nfinally:\n    execute(\"UPDATE workspaces SET name=? WHERE id=?\", (name, otherId))",
            "10:9 StaticCandidate",
        ),
    Row::new("N-after-optional-wrong-row", SQLITE, Never).ts(
        "admin(u, ws.id);\nrequirePublisher?.(u, doc);\nquery(\"UPDATE workspaces SET name=? WHERE id=?\", [name, otherId]);",
        "8:3 StaticCandidate",
    ),
];

const ALL: &[&[Row]] = &[
    CONTROLS,
    RECEIVERS,
    LOADERS,
    REBINDING,
    WRONG_ROW,
    JOINS,
    UNSUPPORTED,
    NESTED,
    OWNERS,
    METHODS,
    OPTIONAL,
    LITERALS,
];

fn rows(test: &str, rows: &[Row]) -> Vec<harness::Run> {
    let mut check = Check::default();
    let runs = rows.iter().flat_map(|row| check.row(row)).collect();
    check.finish(test);
    runs
}

#[test]
fn controls_prove_on_the_shared_route() {
    rows("controls_prove_on_the_shared_route", CONTROLS);
}

#[test]
fn receiver_method_sinks_never_prove() {
    // Each receiver sink is visible as an Unknown Finding at the call (I3).
    for run in rows("receiver_method_sinks_never_prove", RECEIVERS) {
        if run.label.starts_with("N10-db") {
            // I3-alias: the Python submodule alias rows give exactly one
            // Unknown with OpaqueCall at the call; every other N10-db row
            // gives no Finding and no unmodeled entry.
            let alias = [
                "N10-db-py PY",
                "N10-db-py-pkg PY",
                "N10-db-py-pkg-method PY",
                "N10-db-py-mod PY",
                "N10-db-py-top PY",
                "N10-db-py-full PY",
            ];
            let found = harness::shared_at(&run, 7);
            if alias.contains(&run.label.as_str()) {
                assert_eq!(found.len(), 1, "{}", run.label);
                assert!(
                    matches!(found[0].task.state, TaskState::Unknown(_))
                        && harness::has_cause(found[0], Cause::OpaqueCall),
                    "{}",
                    run.label
                );
            } else {
                assert!(run.shared.obligations.is_empty(), "{}", run.label);
            }
            assert!(
                run.shared.coverage.unmodeled_sinks.is_empty(),
                "{}",
                run.label
            );
            continue;
        }
        let found = harness::shared_at(&run, 8);
        assert_eq!(found.len(), 1, "{}", run.label);
        assert!(
            harness::has_cause(found[0], Cause::OpaqueCall),
            "{}",
            run.label
        );
    }
}

#[test]
fn loader_equality_needs_a_successful_await() {
    rows("loader_equality_needs_a_successful_await", LOADERS);
}

#[test]
fn rebinding_never_carries_equality() {
    rows("rebinding_never_carries_equality", REBINDING);
}

#[test]
fn wrong_row_and_swapped_positions_never_prove() {
    rows("wrong_row_and_swapped_positions_never_prove", WRONG_ROW);
}

#[test]
fn alternate_branch_join() {
    rows("alternate_branch_join", JOINS);
}

#[test]
fn unsupported_rows_name_their_cause() {
    for run in rows("unsupported_rows_name_their_cause", UNSUPPORTED) {
        if run.label.starts_with("U-table") {
            assert!(run.shared.obligations.is_empty(), "{}", run.label);
            assert_eq!(
                run.shared.coverage.unmodeled_sinks.len(),
                1,
                "{}",
                run.label
            );
        }
    }
}

#[test]
fn nested_closure_sinks_are_reported() {
    for run in rows("nested_closure_sinks_are_reported", NESTED) {
        let sinks = harness::sink_named_calls(&run);
        assert_eq!(sinks.len(), 1, "{}", run.label);
        let found: Vec<_> = run
            .shared
            .obligations
            .iter()
            .filter(|f| (f.at.line().get() as usize, f.at.column().get() as usize) == sinks[0])
            .collect();
        assert_eq!(found.len(), 1, "{} lost its nested sink", run.label);
        assert!(
            harness::has_cause(found[0], Cause::InterproceduralNotSupported),
            "{}: {:?}",
            run.label,
            found[0].task.state
        );
    }
}

#[test]
fn every_sink_owner_is_covered() {
    for run in rows("every_sink_owner_is_covered", OWNERS) {
        // The entry (twice: one resolved, one on a parameter receiver), a
        // non-entry function, the module body and, in the gapped row, a
        // gapped owner.
        let n = if run.label.starts_with("owners-gapped") {
            5
        } else {
            4
        };
        assert_eq!(harness::sink_named_calls(&run).len(), n, "{}", run.label);
        assert_eq!(run.shared.obligations.len(), n, "{}", run.label);
    }
}

#[test]
fn method_call_slots_skip_the_receiver() {
    rows("method_call_slots_skip_the_receiver", METHODS);
}

#[test]
fn optional_and_construction_calls_match_oxc() {
    rows("optional_and_construction_calls_match_oxc", OPTIONAL);
}

#[test]
fn shared_literal_keys_must_match_the_kept_call() {
    // The unit half (a literal entry moved to another call is dropped) is
    // the test of the same name in `bind::input`.
    rows("shared_literal_keys_must_match_the_kept_call", LITERALS);
}

/// Pin both routes at each site, including the bypass witnesses where
/// both now give candidates. Each construct-free twin proves on both routes.
#[test]
fn shared_gap_entries_are_justified() {
    let find = |name: &str| -> &Row {
        ALL.iter()
            .flat_map(|t| t.iter())
            .find(|r| r.name == name)
            .unwrap_or_else(|| panic!("no row {name}"))
    };
    let entries = harness::SHARED_RESOLVES_OXC_GAP
        .iter()
        .chain(harness::SHARED_REFUTES_OXC_GAP);
    for entry in entries {
        let label = entry.label();
        assert!(!entry.reason.is_empty(), "{label}");
        let row = find(entry.row);
        let lang = row
            .langs()
            .into_iter()
            .find(|l| l.tag() == entry.lang)
            .unwrap_or_else(|| panic!("{label}: no such language"));
        let run = harness::run(row, lang);
        let oxc = run.oxc.as_ref().unwrap();
        assert_eq!(
            harness::states_at(oxc, entry.at),
            [entry.oxc_state()],
            "{label}: Oxc"
        );
        if entry.oxc_state() == "StaticCandidate" {
            assert_eq!(
                harness::witness_at(oxc, entry.at),
                entry.witness,
                "{label}: Oxc nullish bypass"
            );
        }
        assert_eq!(
            harness::states_at(&run.shared, entry.at),
            [entry.shared],
            "{label}: shared"
        );
        // A proof has no bypass, whatever the other route reports.
        let shared_witness = if entry.shared == "Proof" {
            &[][..]
        } else {
            entry.witness
        };
        assert_eq!(
            // The shared route names a loaded row by its call and not by its local.
            harness::witness_at(&run.shared, entry.at)
                .iter()
                .map(|step| step.replace("%t#2", "doc#1"))
                .collect::<Vec<_>>(),
            shared_witness,
            "{label}: shared path witness"
        );
        if entry.twin.is_empty() {
            assert_ne!(entry.shared, "Proof", "{label}: a proof needs a twin");
            continue;
        }
        let twin = find(entry.twin);
        assert!(twin.expect == Proof, "{label}: twin must be a Proof row");
        let run = harness::run(twin, lang);
        for (route, report) in [("oxc", run.oxc.as_ref().unwrap()), ("shared", &run.shared)] {
            assert!(!report.obligations.is_empty(), "{label}: twin {route}");
            for f in &report.obligations {
                assert!(
                    harness::is_proof(&f.task.state),
                    "{label}: twin {route} {:?}",
                    f.task.state
                );
            }
        }
    }
}

#[test]
fn bindings_no_false_proof() {
    let mut check = Check::default();
    for table in ALL {
        for row in *table {
            check.row(row);
        }
    }
    eprintln!("controls {} never-prove {}", check.proofs, check.never);
    assert!(check.never >= 50, "{}", check.never);
    // Every listed difference is live: a key whose difference no longer
    // occurs (for example because the routes now agree) must leave its list.
    let keys = harness::MORE_CONSERVATIVE
        .iter()
        .chain(harness::CAUSE_DIFFERENCE);
    for (key, _) in keys {
        if !check.listed.contains(*key) {
            check.fail(format!(
                "STALE {key}: listed, but the routes no longer differ there"
            ));
        }
    }
    check.finish("bindings_no_false_proof");
}

#[test]
fn bindings_output_is_repeatable() {
    for table in ALL {
        for row in *table {
            for lang in row.langs() {
                let a = harness::run(row, lang);
                let b = harness::run(row, lang);
                assert_eq!(
                    harness::serialized(&a),
                    harness::serialized(&b),
                    "{}",
                    a.label
                );
            }
        }
    }
}

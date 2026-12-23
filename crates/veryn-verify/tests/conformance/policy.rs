//! The policy both route adapters declare for a bound case: one guard, the
//! implication from the guard's predicate to the publish permission, and the
//! sink (and loader) of the case's shared model.
//!
//! Module names are written by hand from the import lines of each grammar's
//! case file. Nothing here reads a binding's expected fields: the only case
//! inputs are its file name, its entry name and its model id.

/// The modules and names one grammar's case file imports.
pub(super) struct Modules {
    /// The module that exports the guard.
    pub(super) auth: &'static str,
    /// The guard's exported name.
    pub(super) guard: &'static str,
    /// The guard's symbol as the corpus spells it in this grammar, used as the
    /// origin symbol of a proof.
    pub(super) guard_symbol: &'static str,
    /// The module that exports the publish function and the database handle.
    pub(super) store: &'static str,
    /// The publish function's exported name.
    pub(super) publish: &'static str,
    /// The database handle's exported name.
    pub(super) db: &'static str,
    /// The loader method on `db`.
    pub(super) load: &'static str,
    /// The SQL method on `db`.
    pub(super) execute: &'static str,
    /// The entrypoint match key, set per lane rather than guessed from the
    /// grammar. `export` for TypeScript, TSX and Python, whose shared route
    /// keeps an export table. `symbol` (the entry function's qualified
    /// symbol, the documented `symbol` match form) for the wave-1 lanes: Go,
    /// Java, C#, PHP and Ruby have no export table, so an `export` match
    /// never gives the entry a role and every targeted entry stays Unknown
    /// with InterproceduralNotSupported whatever the body does. JavaScript
    /// binds the same function under either key (measured, D729); it uses
    /// `symbol` with the other wave-1 lanes. The case entry names are already
    /// the qualified symbols, which the harness compares with each
    /// obligation's owner. The seven wave-2 lanes also use `symbol`.
    pub(super) entry_match: &'static str,
}

/// TypeScript and TSX case files: `import { requirePublisher } from "./auth"`
/// and `import { db, publish } from "./store"`.
pub(super) const TYPESCRIPT: Modules = Modules {
    auth: "./auth",
    guard: "requirePublisher",
    guard_symbol: "./auth#requirePublisher",
    store: "./store",
    publish: "publish",
    db: "db",
    load: "loadDocument",
    execute: "execute",
    entry_match: "export",
};

/// Python case file: `from docflow.auth import require_publisher` and
/// `from docflow.store import db, publish`.
pub(super) const PYTHON: Modules = Modules {
    auth: "docflow.auth",
    guard: "require_publisher",
    guard_symbol: "docflow.auth.require_publisher",
    store: "docflow.store",
    publish: "publish",
    db: "db",
    load: "load_document",
    execute: "execute",
    entry_match: "export",
};

/// JavaScript case file: `import { requirePublisher } from "./auth.js"` and
/// `import { db, publish } from "./store.js"`.
pub(super) const JAVASCRIPT: Modules = Modules {
    auth: "./auth.js",
    guard: "requirePublisher",
    guard_symbol: "./auth.js#requirePublisher",
    store: "./store.js",
    publish: "publish",
    db: "db",
    load: "loadDocument",
    execute: "execute",
    entry_match: "symbol",
};

/// Go case file: `import "example.com/docflow/auth"` and
/// `import "example.com/docflow/store"`, called as `auth.RequirePublisher`,
/// `store.Publish` and `store.DB`.
pub(super) const GO: Modules = Modules {
    auth: "example.com/docflow/auth",
    guard: "RequirePublisher",
    guard_symbol: "example.com/docflow/auth.RequirePublisher",
    store: "example.com/docflow/store",
    publish: "Publish",
    db: "DB",
    load: "LoadDocument",
    execute: "Execute",
    entry_match: "symbol",
};

/// Java case file: `import static com.example.docflow.auth.Access.requirePublisher;`
/// and `import static com.example.docflow.store.Store.db;` (and `.publish`).
pub(super) const JAVA: Modules = Modules {
    auth: "com.example.docflow.auth.Access",
    guard: "requirePublisher",
    guard_symbol: "com.example.docflow.auth.Access.requirePublisher",
    store: "com.example.docflow.store.Store",
    publish: "publish",
    db: "db",
    load: "loadDocument",
    execute: "execute",
    entry_match: "symbol",
};

/// C# case file: `using static Docflow.Auth.Access;` and
/// `using static Docflow.Store.Storage;`, called as `RequirePublisher`,
/// `Publish` and `Db`.
pub(super) const CSHARP: Modules = Modules {
    auth: "Docflow.Auth.Access",
    guard: "RequirePublisher",
    guard_symbol: "Docflow.Auth.Access.RequirePublisher",
    store: "Docflow.Store.Storage",
    publish: "Publish",
    db: "Db",
    load: "LoadDocument",
    execute: "Execute",
    entry_match: "symbol",
};

/// PHP case file: `use function Docflow\Auth\require_publisher;`,
/// `use function Docflow\Store\publish;` and `use Docflow\Store\Db;`.
/// A TOML basic string escapes the namespace separator (see [`text`]).
pub(super) const PHP: Modules = Modules {
    auth: "Docflow\\Auth",
    guard: "require_publisher",
    guard_symbol: "Docflow\\Auth\\require_publisher",
    store: "Docflow\\Store",
    publish: "publish",
    db: "Db",
    load: "loadDocument",
    execute: "execute",
    entry_match: "symbol",
};

/// Ruby case file: `require "docflow/auth"` and `require "docflow/store"`.
/// A Ruby `require` binds no name, so the shared route gives Ruby no import
/// origin; the strings are the required paths and no origin is invented.
pub(super) const RUBY: Modules = Modules {
    auth: "docflow/auth",
    guard: "require_publisher",
    guard_symbol: "Docflow::Auth.require_publisher",
    store: "docflow/store",
    publish: "publish",
    db: "DB",
    load: "load_document",
    execute: "execute",
    entry_match: "symbol",
};

/// Scala case file: `import docflow.auth.requirePublisher`,
/// `import docflow.store.db` and `import docflow.store.publish`.
pub(super) const SCALA: Modules = Modules {
    auth: "docflow.auth",
    guard: "requirePublisher",
    guard_symbol: "docflow.auth.requirePublisher",
    store: "docflow.store",
    publish: "publish",
    db: "db",
    load: "loadDocument",
    execute: "execute",
    entry_match: "symbol",
};

/// C case file: `#include "docflow/auth.h"`, `#include "docflow/store.h"` and
/// `#include "docflow/db.h"`. The corpus declares no database handle: the file
/// calls `execute` and `db_load_document` from `docflow/db.h` as plain
/// functions, a shape the handle-and-method policy here cannot name. `db` is
/// therefore the stem of that header, which is the name of no callee, and no
/// handle is invented. The guard returns an error code, which the `throws`
/// kind in [`text`] does not describe. No C body lowers today; that kind has
/// to change before one does, or an ignored code would count as a check.
pub(super) const C: Modules = Modules {
    auth: "docflow/auth.h",
    guard: "require_publisher",
    guard_symbol: "docflow/auth.h#require_publisher",
    store: "docflow/store.h",
    publish: "publish",
    db: "db",
    load: "db_load_document",
    execute: "execute",
    entry_match: "symbol",
};

/// C++ case file: `using docflow::auth::require_publisher;`,
/// `using docflow::store::db;` and `using docflow::store::publish;`.
pub(super) const CPP: Modules = Modules {
    auth: "docflow::auth",
    guard: "require_publisher",
    guard_symbol: "docflow::auth::require_publisher",
    store: "docflow::store",
    publish: "publish",
    db: "db",
    load: "load_document",
    execute: "execute",
    entry_match: "symbol",
};

/// Lua case file: `local auth = require("docflow.auth")` and
/// `local store = require("docflow.store")`, called as
/// `auth.require_publisher`, `store.publish` and `store.db`.
pub(super) const LUA: Modules = Modules {
    auth: "docflow.auth",
    guard: "require_publisher",
    guard_symbol: "docflow.auth.require_publisher",
    store: "docflow.store",
    publish: "publish",
    db: "db",
    load: "load_document",
    execute: "execute",
    entry_match: "symbol",
};

/// Dart case file: `import 'package:docflow/auth.dart';` and
/// `import 'package:docflow/store.dart';`.
pub(super) const DART: Modules = Modules {
    auth: "package:docflow/auth.dart",
    guard: "requirePublisher",
    guard_symbol: "package:docflow/auth.dart#requirePublisher",
    store: "package:docflow/store.dart",
    publish: "publish",
    db: "db",
    load: "loadDocument",
    execute: "execute",
    entry_match: "symbol",
};

/// Kotlin case file: `import docflow.auth.requirePublisher`,
/// `import docflow.store.db` and `import docflow.store.publish`.
pub(super) const KOTLIN: Modules = Modules {
    auth: "docflow.auth",
    guard: "requirePublisher",
    guard_symbol: "docflow.auth.requirePublisher",
    store: "docflow.store",
    publish: "publish",
    db: "db",
    load: "loadDocument",
    execute: "execute",
    entry_match: "symbol",
};

/// Rust case file: `use crate::auth::{require_publisher, ..}` and
/// `use crate::store::{db, publish, ..}`. The guard returns a `Result`, so the
/// `throws` kind has to change before a Rust body lowers, as for [`C`].
pub(super) const RUST: Modules = Modules {
    auth: "crate::auth",
    guard: "require_publisher",
    guard_symbol: "crate::auth::require_publisher",
    store: "crate::store",
    publish: "publish",
    db: "db",
    load: "load_document",
    execute: "execute",
    entry_match: "symbol",
};

/// The policy for one entry under one shared model, or `None` for a model
/// the adapters do not know. `loads` says that the cases of the grammar load their row;
/// the loader model declares its loader in any case.
pub(super) fn text(
    m: &Modules,
    file: &str,
    entry: &str,
    model: &str,
    loads: bool,
) -> Option<String> {
    // A TOML basic string escapes a backslash (the PHP namespace separator).
    let toml = |s: &str| s.replace('\\', "\\\\");
    let (auth, guard, store, publish, db) = (
        toml(m.auth),
        toml(m.guard),
        toml(m.store),
        toml(m.publish),
        toml(m.db),
    );
    let key = m.entry_match;
    let mut text = format!(
        r#"schema_version = 0
[[entrypoint]]
match = {{ file = "{file}", {key} = "{entry}" }}
principal = "param:0"
[[guard]]
callee = {{ import = "{auth}", name = "{guard}" }}
kind = "throws"
establishes = {{ pred = "CanPublish", args = ["arg:0", "arg:1"] }}
[[implies]]
from = "CanPublish(p,r)"
to = "Allowed(p,'publish',r)"
"#
    );
    if loads || model == "docflow.loader" {
        text.push_str(&format!(
            r#"[[loader]]
callee = {{ import = "{store}", name = "{db}", method = "{load}" }}
returns_row = {{ table = "documents", key_arg = 0 }}
"#,
            load = m.load
        ));
    }
    match model {
        "docflow.publish" => text.push_str(&format!(
            r#"[[sink]]
callee = {{ import = "{store}", name = "{publish}" }}
action = "publish"
resource = "arg:0"
"#
        )),
        "docflow.sql" | "docflow.loader" => {
            text.push_str(&format!(
                r#"[[sink]]
callee = {{ import = "{store}", name = "{db}", method = "{execute}" }}
sql_arg = 0
params_arg = 1
dialect = "postgres"
[sink.tables.documents]
key = "id"
action_for = {{ UPDATE = "publish" }}
"#,
                execute = m.execute
            ));
        }
        _ => return None,
    }
    Some(text)
}

/// The origin symbol for a guard call whose callee the route names `hint`.
pub(super) fn origin_symbol(m: &Modules, hint: &str) -> String {
    if hint == m.guard {
        m.guard_symbol.to_owned()
    } else {
        hint.to_owned()
    }
}

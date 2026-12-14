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
};

/// The policy for one entry under one shared model, or `None` for a model
/// the adapters do not know.
pub(super) fn text(m: &Modules, file: &str, entry: &str, model: &str) -> Option<String> {
    // A TOML basic string escapes a backslash (the PHP namespace separator).
    let toml = |s: &str| s.replace('\\', "\\\\");
    let (auth, guard, store, publish, db) = (
        toml(m.auth),
        toml(m.guard),
        toml(m.store),
        toml(m.publish),
        toml(m.db),
    );
    let mut text = format!(
        r#"schema_version = 0
[[entrypoint]]
match = {{ file = "{file}", export = "{entry}" }}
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
    match model {
        "docflow.publish" => text.push_str(&format!(
            r#"[[sink]]
callee = {{ import = "{store}", name = "{publish}" }}
action = "publish"
resource = "arg:0"
"#
        )),
        "docflow.sql" | "docflow.loader" => {
            if model == "docflow.loader" {
                text.push_str(&format!(
                    r#"[[loader]]
callee = {{ import = "{store}", name = "{db}", method = "{load}" }}
returns_row = {{ table = "documents", key_arg = 0 }}
"#,
                    load = m.load
                ));
            }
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

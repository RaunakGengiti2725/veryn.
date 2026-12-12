//! Step 3: the canonical document and the policy version (IMPLEMENTATION_PLAN.md §7.2,
//! §7.5, §7.11).
//!
//! The canonical document is one object with the members `schema_version`,
//! `entrypoint`, `guard`, `implies`, `predicate`, `loader`, `non_guard`, and `sink`, in
//! that order, written by the A1 canonical writer. It holds the validated model, so it
//! is the same for every document with the same meaning:
//! - each section's rules are sorted by their compact canonical bytes;
//! - implication variables are renamed `v0`, `v1`, … by first occurrence;
//! - defaults are written out: `pure = false`, an empty `context`, an absent `arity` or
//!   `method` as `null`;
//! - `predicate` maps every defined predicate (the six built-ins and every predicate a
//!   guard establishes) to its arity, its effective triggers (the default set when the
//!   document has no entry), and its context.
//!
//! The policy version is `ContentDigest::policy` over the compact form: BLAKE3 in
//! key-derivation mode with the context `veryn 2026-12 policy v0`. It is distinct from
//! the snapshot's `raw_digest` of the policy text.

use std::collections::BTreeMap;

use veryn_core::canon::{ToCanonical, ValueWriter, Written, to_pretty_document};
use veryn_core::id::ContentDigest;

use super::model::{Entrypoint, Guard, Implication, Loader, NonGuard, Policy, PredicateInfo};
use super::parse::SCHEMA_VERSION;

/// A borrowed view of a policy without its version.
pub(super) struct CanonicalDocument<'a> {
    schema_version: i64,
    entrypoint: &'a [Entrypoint],
    guard: &'a [Guard],
    implies: &'a [Implication],
    predicate: &'a BTreeMap<String, PredicateInfo>,
    loader: &'a [Loader],
    non_guard: &'a [NonGuard],
    sink: Vec<&'a dyn ToCanonical>,
}

impl<'a> CanonicalDocument<'a> {
    pub(super) fn of(policy: &'a Policy) -> Self {
        // The wire format has one sink array, regardless of the rule form.
        let mut sink: Vec<&dyn ToCanonical> = policy
            .sinks()
            .iter()
            .map(|s| s as &dyn ToCanonical)
            .chain(
                policy
                    .explicit_sinks()
                    .iter()
                    .map(|s| s as &dyn ToCanonical),
            )
            .collect();
        sink.sort_by_cached_key(|s| veryn_core::canon::to_compact_string(*s));
        CanonicalDocument {
            schema_version: SCHEMA_VERSION,
            entrypoint: &policy.entrypoint,
            guard: &policy.guard,
            implies: &policy.implies,
            predicate: &policy.predicate,
            loader: &policy.loader,
            non_guard: &policy.non_guard,
            sink,
        }
    }
}

impl ToCanonical for CanonicalDocument<'_> {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        let CanonicalDocument {
            schema_version,
            entrypoint,
            guard,
            implies,
            predicate,
            loader,
            non_guard,
            sink,
        } = self;
        out.object(|members| {
            members.field("schema_version", schema_version);
            members.field("entrypoint", entrypoint);
            members.field("guard", guard);
            members.field("implies", implies);
            members.field("predicate", predicate);
            members.field("loader", loader);
            members.field("non_guard", non_guard);
            members.field("sink", sink);
        })
    }
}

/// The compact canonical document, with no trailing newline: the digest input.
#[cfg(test)]
pub(super) fn compact(policy: &Policy) -> String {
    veryn_core::canon::to_compact_string(&CanonicalDocument::of(policy))
}

/// The pretty canonical document, ending with one newline.
pub(super) fn pretty_document(policy: &Policy) -> String {
    to_pretty_document(&CanonicalDocument::of(policy))
}

/// The policy version of `policy` (its own `version` field is not read).
pub(super) fn version(policy: &Policy) -> ContentDigest {
    ContentDigest::policy(&CanonicalDocument::of(policy))
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::fmt::Write as _;
    use std::sync::OnceLock;

    use proptest::prelude::*;
    use veryn_core::id::ContentDigest;

    use super::super::test_fixtures::{PLAN_6_2, accepted, plan_plus, plan_with};
    use super::super::{Policy, parse};
    use super::{compact, version};
    use crate::test_support::{SplitMix64, proptest_config};

    /// The canonical document of [`PLAN_6_2`], written by hand from IMPLEMENTATION_PLAN.md
    /// §6.2 and the rules in this module's documentation, not printed by the code under
    /// test.
    const GOLDEN_COMPACT: &str = concat!(
        r#"{"schema_version":0,"#,
        r#""entrypoint":[{"match":{"file":"src/workspace.ts","export":"updateWorkspace"},"principal":"param:0","context":[]}],"#,
        r#""guard":["#,
        r#"{"callee":{"import":"./auth","name":"requireServiceWrite","method":null},"kind":"async_throws","establishes":{"pred":"ServiceWrite","args":["arg:0","arg:1"]},"arity":null,"context":[]},"#,
        r#"{"callee":{"import":"./auth","name":"requireWorkspaceAdmin","method":null},"kind":"async_throws","establishes":{"pred":"WorkspaceAdmin","args":["arg:0","arg:1"]},"arity":null,"context":[]}],"#,
        r#""implies":["#,
        r#"{"from":{"pred":"ServiceWrite","args":[{"var":"v0"},{"var":"v1"}]},"to":{"pred":"Allowed","args":[{"var":"v0"},{"const":"update"},{"var":"v1"}]},"context":[]},"#,
        r#"{"from":{"pred":"WorkspaceAdmin","args":[{"var":"v0"},{"var":"v1"}]},"to":{"pred":"Allowed","args":[{"var":"v0"},{"const":"update"},{"var":"v1"}]},"context":[]}],"#,
        r#""predicate":{"#,
        r#""Allowed":{"arity":3,"invalidated_by":["alias_mutation","field_write"],"context":[]},"#,
        r#""Authenticated":{"arity":1,"invalidated_by":["alias_mutation","field_write"],"context":[]},"#,
        r#""Equal":{"arity":2,"invalidated_by":["alias_mutation","field_write"],"context":[]},"#,
        r#""InTx":{"arity":1,"invalidated_by":["alias_mutation","field_write"],"context":[]},"#,
        r#""MemberOf":{"arity":2,"invalidated_by":["alias_mutation","field_write"],"context":[]},"#,
        r#""ServiceWrite":{"arity":2,"invalidated_by":["alias_mutation","field_write"],"context":[]},"#,
        r#""WithinRoot":{"arity":2,"invalidated_by":["alias_mutation","field_write"],"context":[]},"#,
        r#""WorkspaceAdmin":{"arity":2,"invalidated_by":["alias_mutation","await","field_write"],"context":[]}},"#,
        r#""loader":[{"callee":{"import":"./db","name":"db","method":"loadWorkspace"},"returns_row":{"table":"workspaces","key_arg":0},"arity":null,"context":[]}],"#,
        r#""non_guard":[],"#,
        r#""sink":[{"callee":{"import":"./db","name":"db","method":"query"},"sql_arg":0,"params_arg":1,"dialect":"postgres","#,
        r#""tables":{"workspaces":{"key":"id","action_for":{"DELETE":"delete","UPDATE":"update"}}},"arity":null,"context":[]}]}"#,
    );

    /// `blake3::Hasher::new_derive_key("veryn 2026-12 policy v0")` over [`GOLDEN_COMPACT`],
    /// computed by an independent scratch program that depends only on blake3 1.8.9
    /// (recorded in IMPLEMENTATION_PLAN.md §19, A4).
    const GOLDEN_VERSION: &str =
        "b3:f8e34a27df27cd146de1e910e903835534f449c5d28c149d9a2ed6315b1059c9";

    /// Plain (unkeyed) BLAKE3 of [`GOLDEN_COMPACT`], from the same program.
    const GOLDEN_UNKEYED: &str =
        "b3:a5c4103bf1212aae518d97a73d1fb4e15c29fda869d6992d9fe0bb9919f7b87f";

    /// `base` with each `old` (which must occur exactly once at that point) replaced.
    fn edited(base: &str, edits: &[(&str, &str)]) -> String {
        let mut text = base.to_owned();
        for (old, new) in edits {
            assert_eq!(
                text.matches(old).count(),
                1,
                "{old:?} must occur exactly once"
            );
            text = text.replacen(old, new, 1);
        }
        text
    }

    #[test]
    fn plan_6_2_has_the_hand_written_canonical_document() {
        assert_eq!(compact(&accepted(PLAN_6_2)), GOLDEN_COMPACT);
    }

    #[test]
    fn plan_6_2_has_the_independently_computed_version() {
        let policy = accepted(PLAN_6_2);
        assert_eq!(policy.version().to_string(), GOLDEN_VERSION);
        assert_eq!(version(&policy), *policy.version());
    }

    #[test]
    fn the_version_is_keyed_and_is_not_the_raw_digest() {
        let policy = accepted(PLAN_6_2);
        let unkeyed = ContentDigest::of_bytes(GOLDEN_COMPACT.as_bytes());
        assert_eq!(unkeyed.to_string(), GOLDEN_UNKEYED);
        assert_ne!(*policy.version(), unkeyed);
        assert_ne!(
            *policy.version(),
            ContentDigest::of_bytes(PLAN_6_2.as_bytes())
        );
    }

    #[test]
    fn the_pretty_document_is_the_compact_document_spread_out() {
        let pretty = accepted(PLAN_6_2).canonical_document();
        assert!(pretty.ends_with("}\n") && !pretty.ends_with("\n\n"));
        assert!(pretty.lines().count() > 1);
        // No string in this document holds whitespace, so dropping all of it must give
        // the compact form back.
        let squeezed: String = pretty
            .chars()
            .filter(|c| !c.is_ascii_whitespace())
            .collect();
        assert_eq!(squeezed, GOLDEN_COMPACT);
    }

    #[test]
    fn written_defaults_hash_like_omitted_ones() {
        let omitted =
            plan_plus("[[non_guard]]\ncallee = { import = \"./log\", name = \"audit\" }\n");
        let written = edited(
            PLAN_6_2,
            &[
                (
                    "principal = \"param:0\"",
                    "principal = \"param:0\"\ncontext = []",
                ),
                (
                    "establishes = { pred = \"WorkspaceAdmin\", args = [\"arg:0\", \"arg:1\"] }",
                    "establishes = { pred = \"WorkspaceAdmin\", args = [\"arg:0\", \"arg:1\"] }\ncontext = []",
                ),
                (
                    "from = \"WorkspaceAdmin(p, r)\"",
                    "context = []\nfrom = \"WorkspaceAdmin(p, r)\"",
                ),
                (
                    "name = \"WorkspaceAdmin\"",
                    "name = \"WorkspaceAdmin\"\ncontext = []",
                ),
                (
                    "returns_row = { table = \"workspaces\", key_arg = 0 }",
                    "returns_row = { table = \"workspaces\", key_arg = 0 }\ncontext = []",
                ),
                (
                    "dialect = \"postgres\"",
                    "dialect = \"postgres\"\ncontext = []",
                ),
            ],
        );
        let written = format!(
            "{written}\n[[non_guard]]\ncallee = {{ import = \"./log\", name = \"audit\" }}\npure = false\ncontext = []\n\n\
             [[predicate]]\nname = \"ServiceWrite\"\ninvalidated_by = [\"field_write\", \"alias_mutation\"]\n\n\
             [[predicate]]\nname = \"Allowed\"\ninvalidated_by = [\"alias_mutation\", \"field_write\"]\ncontext = []\n"
        );
        let (omitted, written) = (accepted(&omitted), accepted(&written));
        assert_eq!(compact(&written), compact(&omitted));
        assert_eq!(written.version(), omitted.version());

        // An entry listing exactly the default set is the same as no entry.
        let default_set = plan_with(
            "invalidated_by = [\"field_write\", \"alias_mutation\", \"await\"]",
            "invalidated_by = [\"alias_mutation\", \"field_write\"]",
        );
        let no_entry = edited(
            PLAN_6_2,
            &[(
                "[[predicate]]                         # predicates without an entry use the default set (§7.5)\n\
                 name = \"WorkspaceAdmin\"\n\
                 invalidated_by = [\"field_write\", \"alias_mutation\", \"await\"]\n",
                "",
            )],
        );
        assert_eq!(
            accepted(&default_set).version(),
            accepted(&no_entry).version()
        );
    }

    /// [`PLAN_6_2`] reordered (rules, sections, keys), re-spelled (quoting, escapes,
    /// integer bases, inline tables, dotted keys, subtable headers, atom whitespace),
    /// re-commented, and with other implication variable names.
    const PLAN_6_2_RESPELLED: &str = r#"
# Same meaning as the §6.2 policy. [[guard]] in a comment is ignored.
schema_version = 0x0

[[sink]]
dialect = 'postgres'
params_arg = +1
sql_arg = 0o0
callee.method = "query"
callee . name = "db"
callee."import" = './db'
[sink.tables.workspaces]
action_for.DELETE = "delete"
action_for.'UPDATE' = "update"
key = "id"

[[implies]]
to = "Allowed( who ,'update', what )"
from = "WorkspaceAdmin(who,what)"

[[predicate]]
invalidated_by = [ "await", "alias_mutation", "field_write", ]
name = "WorkspaceAdmin"

[[guard]]
establishes = { args = ["arg:0", "arg:1"], pred = "WorkspaceAdmin" }
kind = "async_throws"
callee = { name = "requireWorkspaceAdmin", import = "./auth" }

[[loader]]
returns_row.key_arg = 0b0
returns_row.table = "workspaces"
[ loader . callee ]
method = "loadWorkspace"
name = "db"
import = "./db"

[[implies]]
from = "ServiceWrite(a,  b)"
to = "Allowed(a, 'update', b)"   # 'update' is a constant

[[entrypoint]]
principal = "param:0"
[entrypoint.match]
export = "updateWorkspace"
file = "src/workspace.ts"

[[guard]]
kind = "async_throws"
[guard.establishes]
pred = "ServiceWrite"
args = [
  "arg:0",  # the principal
  "arg:1",
]
[guard.callee]
import = "./auth"
name = "requireServiceWrite"
"#;

    #[test]
    fn a_respelled_document_has_the_same_canonical_document_and_version() {
        let respelled = accepted(PLAN_6_2_RESPELLED);
        assert_eq!(compact(&respelled), GOLDEN_COMPACT);
        assert_eq!(respelled.version().to_string(), GOLDEN_VERSION);
    }

    #[test]
    fn every_semantic_change_changes_the_version() {
        let p = |old: &str, new: &str| plan_with(old, new);
        let variants: Vec<(&str, String)> = vec![
            ("base", PLAN_6_2.to_owned()),
            (
                "export name",
                p(
                    "export = \"updateWorkspace\"",
                    "export = \"updateWorkspaces\"",
                ),
            ),
            (
                "export to symbol",
                p(
                    "export = \"updateWorkspace\"",
                    "symbol = \"updateWorkspace\"",
                ),
            ),
            (
                "entry file",
                p(
                    "file = \"src/workspace.ts\"",
                    "file = \"src/workspaces.ts\"",
                ),
            ),
            (
                "principal index",
                p("principal = \"param:0\"", "principal = \"param:1\""),
            ),
            (
                "principal field",
                p("principal = \"param:0\"", "principal = \"param:0.user\""),
            ),
            (
                "entry context",
                p(
                    "principal = \"param:0\"",
                    "principal = \"param:0\"\ncontext = [\"Tenant\"]",
                ),
            ),
            (
                "entry other context",
                p(
                    "principal = \"param:0\"",
                    "principal = \"param:0\"\ncontext = [\"Region\"]",
                ),
            ),
            (
                "entry two contexts",
                p(
                    "principal = \"param:0\"",
                    "principal = \"param:0\"\ncontext = [\"Region\", \"Tenant\"]",
                ),
            ),
            (
                "guard kind",
                p(
                    "requireServiceWrite\" }\nkind = \"async_throws\"",
                    "requireServiceWrite\" }\nkind = \"throws\"",
                ),
            ),
            (
                "guard role field",
                p(
                    "args = [\"arg:0\", \"arg:1\"] }   # roles",
                    "args = [\"arg:0\", \"arg:1.id\"] }   # roles",
                ),
            ),
            (
                "guard roles swapped",
                p(
                    "args = [\"arg:0\", \"arg:1\"] }   # roles",
                    "args = [\"arg:1\", \"arg:0\"] }   # roles",
                ),
            ),
            (
                "guard callee name",
                p(
                    "name = \"requireServiceWrite\" }",
                    "name = \"requireServiceWriter\" }",
                ),
            ),
            (
                "guard callee method",
                p(
                    "name = \"requireServiceWrite\" }",
                    "name = \"requireServiceWrite\", method = \"check\" }",
                ),
            ),
            (
                "guard import",
                p(
                    "{ import = \"./auth\", name = \"requireWorkspaceAdmin\" }",
                    "{ import = \"./authz\", name = \"requireWorkspaceAdmin\" }",
                ),
            ),
            (
                "guard arity",
                p(
                    "establishes = { pred = \"WorkspaceAdmin\", args = [\"arg:0\", \"arg:1\"] }",
                    "establishes = { pred = \"WorkspaceAdmin\", args = [\"arg:0\", \"arg:1\"] }\narity = 2",
                ),
            ),
            (
                "guard context",
                p(
                    "establishes = { pred = \"WorkspaceAdmin\", args = [\"arg:0\", \"arg:1\"] }",
                    "establishes = { pred = \"WorkspaceAdmin\", args = [\"arg:0\", \"arg:1\"] }\ncontext = [\"Tenant\"]",
                ),
            ),
            (
                "implication action",
                p(
                    "from = \"WorkspaceAdmin(p, r)\"\nto = \"Allowed(p, 'update', r)\"",
                    "from = \"WorkspaceAdmin(p, r)\"\nto = \"Allowed(p, 'delete', r)\"",
                ),
            ),
            (
                "implication conclusion order",
                p(
                    "from = \"WorkspaceAdmin(p, r)\"\nto = \"Allowed(p, 'update', r)\"",
                    "from = \"WorkspaceAdmin(p, r)\"\nto = \"Allowed(r, 'update', p)\"",
                ),
            ),
            (
                "implication premise order",
                p(
                    "from = \"ServiceWrite(p, r)\"",
                    "from = \"ServiceWrite(r, p)\"",
                ),
            ),
            (
                "implication context",
                p(
                    "from = \"WorkspaceAdmin(p, r)\"",
                    "from = \"WorkspaceAdmin(p, r)\"\ncontext = [\"Tenant\"]",
                ),
            ),
            (
                "trigger dropped",
                p(
                    "[\"field_write\", \"alias_mutation\", \"await\"]",
                    "[\"field_write\", \"await\"]",
                ),
            ),
            (
                "trigger added",
                p(
                    "[\"field_write\", \"alias_mutation\", \"await\"]",
                    "[\"field_write\", \"alias_mutation\", \"await\", \"field_write:id\"]",
                ),
            ),
            (
                "trigger narrowed",
                p(
                    "[\"field_write\", \"alias_mutation\", \"await\"]",
                    "[\"field_write:id\", \"alias_mutation\", \"await\"]",
                ),
            ),
            (
                "default set entry",
                p(
                    "[\"field_write\", \"alias_mutation\", \"await\"]",
                    "[\"field_write\", \"alias_mutation\"]",
                ),
            ),
            (
                "predicate context",
                p(
                    "name = \"WorkspaceAdmin\"",
                    "name = \"WorkspaceAdmin\"\ncontext = [\"Tenant\"]",
                ),
            ),
            (
                "loader table",
                p(
                    "table = \"workspaces\", key_arg = 0",
                    "table = \"workspace\", key_arg = 0",
                ),
            ),
            (
                "loader key",
                p(
                    "table = \"workspaces\", key_arg = 0",
                    "table = \"workspaces\", key_arg = 1",
                ),
            ),
            (
                "loader method",
                p("method = \"loadWorkspace\"", "method = \"loadWorkspaces\""),
            ),
            (
                "loader arity",
                p(
                    "returns_row = { table = \"workspaces\", key_arg = 0 }",
                    "returns_row = { table = \"workspaces\", key_arg = 0 }\narity = 1",
                ),
            ),
            (
                "sink arguments swapped",
                p("sql_arg = 0\nparams_arg = 1", "sql_arg = 1\nparams_arg = 0"),
            ),
            ("sink params", p("params_arg = 1", "params_arg = 2")),
            (
                "dialect sqlite",
                p("dialect = \"postgres\"", "dialect = \"sqlite\""),
            ),
            (
                "dialect generic",
                p("dialect = \"postgres\"", "dialect = \"generic\""),
            ),
            (
                "dialect mysql",
                p("dialect = \"postgres\"", "dialect = \"mysql\""),
            ),
            (
                "sink arity",
                p(
                    "dialect = \"postgres\"",
                    "dialect = \"postgres\"\narity = 2",
                ),
            ),
            (
                "sink context",
                p(
                    "dialect = \"postgres\"",
                    "dialect = \"postgres\"\ncontext = [\"Tenant\"]",
                ),
            ),
            ("table key", p("key = \"id\"", "key = \"workspace_id\"")),
            (
                "table name",
                p("[sink.tables.workspaces]", "[sink.tables.workspace]"),
            ),
            (
                "action added",
                p(
                    "{ UPDATE = \"update\", DELETE = \"delete\" }",
                    "{ UPDATE = \"update\", DELETE = \"delete\", INSERT = \"create\" }",
                ),
            ),
            (
                "action dropped",
                p(
                    "{ UPDATE = \"update\", DELETE = \"delete\" }",
                    "{ UPDATE = \"update\" }",
                ),
            ),
            (
                "action renamed",
                p(
                    "{ UPDATE = \"update\", DELETE = \"delete\" }",
                    "{ UPDATE = \"write\", DELETE = \"delete\" }",
                ),
            ),
            (
                "actions swapped",
                p(
                    "{ UPDATE = \"update\", DELETE = \"delete\" }",
                    "{ UPDATE = \"delete\", DELETE = \"update\" }",
                ),
            ),
            (
                "second table",
                plan_plus(
                    "[sink.tables.members]\nkey = \"id\"\naction_for = { DELETE = \"delete\" }\n",
                ),
            ),
            (
                "non_guard",
                plan_plus("[[non_guard]]\ncallee = { import = \"./log\", name = \"audit\" }\n"),
            ),
            (
                "pure non_guard",
                plan_plus(
                    "[[non_guard]]\ncallee = { import = \"./log\", name = \"audit\" }\npure = true\n",
                ),
            ),
            (
                "extra implication",
                plan_plus(
                    "[[implies]]\nfrom = \"ServiceWrite(p, r)\"\nto = \"Allowed(p, 'delete', r)\"\n",
                ),
            ),
            (
                "extra entrypoint",
                plan_plus(
                    "[[entrypoint]]\nmatch = { file = \"src/workspace.ts\", export = \"deleteWorkspace\" }\nprincipal = \"param:0\"\n",
                ),
            ),
            (
                "extra guard",
                plan_plus(
                    "[[guard]]\ncallee = { import = \"./session\", name = \"session\", method = \"check\" }\nkind = \"returns_checked\"\nestablishes = { pred = \"Authenticated\", args = [\"ret\"] }\n",
                ),
            ),
        ];
        let mut seen: BTreeMap<String, &str> = BTreeMap::new();
        for (label, text) in &variants {
            let version = accepted(text).version().to_string();
            if let Some(previous) = seen.insert(version, label) {
                panic!("{label:?} has the same version as {previous:?}");
            }
        }
        assert_eq!(seen.len(), variants.len());
    }

    // --- Random renderings of one policy -------------------------------------------------

    /// An implication term in the renderer's model: variable `i` or an action constant.
    #[derive(Clone, Copy)]
    enum T {
        Var(usize),
        Const(&'static str),
    }

    /// A value in the renderer's model of a policy document.
    #[derive(Clone)]
    enum Val {
        Str(&'static str),
        Int(u64),
        Bool(bool),
        /// An ordered list (roles).
        List(&'static [&'static str]),
        /// A list that is a set (`invalidated_by`, `context`): any order.
        Set(&'static [&'static str]),
        /// An implication atom, written as a string.
        Atom(&'static str, Vec<T>),
        Table(Vec<Field>),
    }

    #[derive(Clone)]
    struct Field {
        key: &'static str,
        val: Val,
        /// The value is the default: the field may be left out.
        default: bool,
    }

    struct Block {
        section: &'static str,
        fields: Vec<Field>,
        /// The block only restates defaults: it may be left out.
        default: bool,
    }

    fn f(key: &'static str, val: Val) -> Field {
        Field {
            key,
            val,
            default: false,
        }
    }

    fn d(key: &'static str, val: Val) -> Field {
        Field {
            key,
            val,
            default: true,
        }
    }

    fn table(fields: Vec<Field>) -> Val {
        Val::Table(fields)
    }

    fn callee(import: &'static str, name: &'static str, method: Option<&'static str>) -> Val {
        let mut fields = vec![f("import", Val::Str(import)), f("name", Val::Str(name))];
        if let Some(method) = method {
            fields.push(f("method", Val::Str(method)));
        }
        Val::Table(fields)
    }

    fn block(section: &'static str, fields: Vec<Field>) -> Block {
        Block {
            section,
            fields,
            default: false,
        }
    }

    fn implies(from: Val, to: Val, context: Option<&'static [&'static str]>) -> Block {
        let context = match context {
            Some(names) => f("context", Val::Set(names)),
            None => d("context", Val::Set(&[])),
        };
        block("implies", vec![f("from", from), f("to", to), context])
    }

    /// A policy that uses every section and option of the A4 subset. [`RICH`] is the
    /// same policy written plainly by hand.
    fn rich_model() -> Vec<Block> {
        use T::{Const, Var};
        let no_context = || d("context", Val::Set(&[]));
        vec![
            block(
                "entrypoint",
                vec![
                    f(
                        "match",
                        table(vec![
                            f("file", Val::Str("src/workspace.ts")),
                            f("export", Val::Str("updateWorkspace")),
                        ]),
                    ),
                    f("principal", Val::Str("param:0")),
                    no_context(),
                ],
            ),
            block(
                "entrypoint",
                vec![
                    f(
                        "match",
                        table(vec![
                            f("file", Val::Str("src/admin/ops.ts")),
                            f("symbol", Val::Str("Ops.purge")),
                        ]),
                    ),
                    f("principal", Val::Str("param:1.user")),
                    f("context", Val::Set(&["Tenant"])),
                ],
            ),
            block(
                "guard",
                vec![
                    f("callee", callee("./auth", "requireServiceWrite", None)),
                    f("kind", Val::Str("async_throws")),
                    f(
                        "establishes",
                        table(vec![
                            f("pred", Val::Str("ServiceWrite")),
                            f("args", Val::List(&["arg:0", "arg:1"])),
                        ]),
                    ),
                    no_context(),
                ],
            ),
            block(
                "guard",
                vec![
                    f("callee", callee("./auth", "requireWorkspaceAdmin", None)),
                    f("kind", Val::Str("async_throws")),
                    f(
                        "establishes",
                        table(vec![
                            f("pred", Val::Str("WorkspaceAdmin")),
                            f("args", Val::List(&["arg:0", "arg:1.id"])),
                        ]),
                    ),
                    f("arity", Val::Int(2)),
                    no_context(),
                ],
            ),
            block(
                "guard",
                vec![
                    f("callee", callee("./session", "session", Some("check"))),
                    f("kind", Val::Str("returns_checked")),
                    f(
                        "establishes",
                        table(vec![
                            f("pred", Val::Str("Authenticated")),
                            f("args", Val::List(&["ret"])),
                        ]),
                    ),
                    f("context", Val::Set(&["Region", "Tenant"])),
                ],
            ),
            implies(
                Val::Atom("ServiceWrite", vec![Var(0), Var(1)]),
                Val::Atom("Allowed", vec![Var(0), Const("update"), Var(1)]),
                None,
            ),
            implies(
                Val::Atom("WorkspaceAdmin", vec![Var(0), Var(1)]),
                Val::Atom("Allowed", vec![Var(0), Const("update"), Var(1)]),
                None,
            ),
            implies(
                Val::Atom("WorkspaceAdmin", vec![Var(0), Var(1)]),
                Val::Atom("Allowed", vec![Var(0), Const("delete"), Var(1)]),
                Some(&["Region"]),
            ),
            block(
                "predicate",
                vec![
                    f("name", Val::Str("WorkspaceAdmin")),
                    f(
                        "invalidated_by",
                        Val::Set(&["field_write", "alias_mutation", "await"]),
                    ),
                    no_context(),
                ],
            ),
            block(
                "predicate",
                vec![
                    f("name", Val::Str("ServiceWrite")),
                    f(
                        "invalidated_by",
                        Val::Set(&["field_write:tenantId", "await"]),
                    ),
                    f("context", Val::Set(&["Tenant"])),
                ],
            ),
            Block {
                default: true,
                ..block(
                    "predicate",
                    vec![
                        f("name", Val::Str("Authenticated")),
                        f(
                            "invalidated_by",
                            Val::Set(&["alias_mutation", "field_write"]),
                        ),
                        no_context(),
                    ],
                )
            },
            Block {
                default: true,
                ..block(
                    "predicate",
                    vec![
                        f("name", Val::Str("Allowed")),
                        f(
                            "invalidated_by",
                            Val::Set(&["field_write", "alias_mutation"]),
                        ),
                        no_context(),
                    ],
                )
            },
            block(
                "loader",
                vec![
                    f("callee", callee("./db", "db", Some("loadWorkspace"))),
                    f(
                        "returns_row",
                        table(vec![
                            f("table", Val::Str("workspaces")),
                            f("key_arg", Val::Int(0)),
                        ]),
                    ),
                    no_context(),
                ],
            ),
            block(
                "non_guard",
                vec![
                    f("callee", callee("./db", "loadWorkspaceName", None)),
                    f("pure", Val::Bool(true)),
                    no_context(),
                ],
            ),
            block(
                "non_guard",
                vec![
                    f("callee", callee("./log", "default", None)),
                    d("pure", Val::Bool(false)),
                    no_context(),
                ],
            ),
            block(
                "sink",
                vec![
                    f("callee", callee("./db", "db", Some("query"))),
                    f("sql_arg", Val::Int(0)),
                    f("params_arg", Val::Int(1)),
                    f("dialect", Val::Str("postgres")),
                    f(
                        "tables",
                        table(vec![
                            f(
                                "workspaces",
                                table(vec![
                                    f("key", Val::Str("id")),
                                    f(
                                        "action_for",
                                        table(vec![
                                            f("UPDATE", Val::Str("update")),
                                            f("DELETE", Val::Str("delete")),
                                        ]),
                                    ),
                                ]),
                            ),
                            f(
                                "members",
                                table(vec![
                                    f("key", Val::Str("workspace_id")),
                                    f(
                                        "action_for",
                                        table(vec![
                                            f("INSERT", Val::Str("invite")),
                                            f("DELETE", Val::Str("remove")),
                                        ]),
                                    ),
                                ]),
                            ),
                        ]),
                    ),
                    no_context(),
                ],
            ),
            block(
                "sink",
                vec![
                    f("callee", callee("./legacy", "client", Some("exec"))),
                    f("sql_arg", Val::Int(1)),
                    f("params_arg", Val::Int(2)),
                    f("dialect", Val::Str("sqlite")),
                    f(
                        "tables",
                        table(vec![f(
                            "audit",
                            table(vec![
                                f("key", Val::Str("id")),
                                f("action_for", table(vec![f("SELECT", Val::Str("read"))])),
                            ]),
                        )]),
                    ),
                    f("arity", Val::Int(17)),
                    f("context", Val::Set(&["Tenant"])),
                ],
            ),
        ]
    }

    /// The policy of [`rich_model`], written plainly by hand.
    const RICH: &str = r#"schema_version = 0

[[entrypoint]]
match = { file = "src/workspace.ts", export = "updateWorkspace" }
principal = "param:0"

[[entrypoint]]
match = { file = "src/admin/ops.ts", symbol = "Ops.purge" }
principal = "param:1.user"
context = ["Tenant"]

[[guard]]
callee = { import = "./auth", name = "requireServiceWrite" }
kind = "async_throws"
establishes = { pred = "ServiceWrite", args = ["arg:0", "arg:1"] }

[[guard]]
callee = { import = "./auth", name = "requireWorkspaceAdmin" }
kind = "async_throws"
establishes = { pred = "WorkspaceAdmin", args = ["arg:0", "arg:1.id"] }
arity = 2

[[guard]]
callee = { import = "./session", name = "session", method = "check" }
kind = "returns_checked"
establishes = { pred = "Authenticated", args = ["ret"] }
context = ["Region", "Tenant"]

[[implies]]
from = "ServiceWrite(p, r)"
to = "Allowed(p, 'update', r)"

[[implies]]
from = "WorkspaceAdmin(p, r)"
to = "Allowed(p, 'update', r)"

[[implies]]
from = "WorkspaceAdmin(p, r)"
to = "Allowed(p, 'delete', r)"
context = ["Region"]

[[predicate]]
name = "WorkspaceAdmin"
invalidated_by = ["field_write", "alias_mutation", "await"]

[[predicate]]
name = "ServiceWrite"
invalidated_by = ["field_write:tenantId", "await"]
context = ["Tenant"]

[[loader]]
callee = { import = "./db", name = "db", method = "loadWorkspace" }
returns_row = { table = "workspaces", key_arg = 0 }

[[non_guard]]
callee = { import = "./db", name = "loadWorkspaceName" }
pure = true

[[non_guard]]
callee = { import = "./log", name = "default" }

[[sink]]
callee = { import = "./db", name = "db", method = "query" }
sql_arg = 0
params_arg = 1
dialect = "postgres"

[sink.tables.workspaces]
key = "id"
action_for = { UPDATE = "update", DELETE = "delete" }

[sink.tables.members]
key = "workspace_id"
action_for = { INSERT = "invite", DELETE = "remove" }

[[sink]]
callee = { import = "./legacy", name = "client", method = "exec" }
sql_arg = 1
params_arg = 2
dialect = "sqlite"
arity = 17
context = ["Tenant"]

[sink.tables.audit]
key = "id"
action_for = { SELECT = "read" }
"#;

    /// Writes one random rendering of a model, recording which spellings it used.
    struct Renderer {
        rng: SplitMix64,
        out: String,
        used: BTreeSet<&'static str>,
    }

    impl Renderer {
        fn render(seed: u64, model: &[Block]) -> (String, BTreeSet<&'static str>) {
            let mut r = Renderer {
                rng: SplitMix64(seed),
                out: String::new(),
                used: BTreeSet::new(),
            };
            r.comment_lines();
            r.out.push_str("schema_version");
            r.equals();
            let zero = r.int(0);
            r.out.push_str(&zero);
            r.end_line();
            let mut blocks: Vec<&Block> = Vec::new();
            for block in model {
                if block.default && r.rng.coin() {
                    r.used.insert("omitted default block");
                } else {
                    if block.default {
                        r.used.insert("written default block");
                    }
                    blocks.push(block);
                }
            }
            r.rng.shuffle(&mut blocks);
            if r.rng.coin() {
                // Keep each section's rules together, in a random section order.
                let mut order = [
                    "entrypoint",
                    "guard",
                    "implies",
                    "predicate",
                    "loader",
                    "non_guard",
                    "sink",
                ];
                r.rng.shuffle(&mut order);
                blocks.sort_by_key(|block| {
                    order.iter().position(|section| *section == block.section)
                });
            }
            let sections: Vec<&str> = blocks.iter().map(|block| block.section).collect();
            if sections.iter().enumerate().any(|(at, section)| {
                sections[..at].contains(section) && sections[at - 1] != *section
            }) {
                r.used.insert("interleaved sections");
            }
            for block in blocks {
                r.block(block);
            }
            (r.out, r.used)
        }

        fn block(&mut self, block: &Block) {
            self.comment_lines();
            let mut pool = [
                "p",
                "r",
                "x",
                "y",
                "who",
                "what",
                "_a",
                "b2",
                "principal",
                "resource",
            ];
            self.rng.shuffle(&mut pool);
            if pool[..2] != ["p", "r"] {
                self.used.insert("renamed variables");
            }
            let header = self.path(&[block.section]);
            let _ = write!(self.out, "[[{header}]]");
            self.end_line();
            self.body(&[block.section], &block.fields, &pool[..2]);
        }

        /// The fields of a table whose header has just been written: plain and dotted
        /// keys first, then sub-tables under their own headers.
        fn body(&mut self, path: &[&'static str], fields: &[Field], names: &[&str]) {
            let mut keys = Vec::new();
            let mut headers = Vec::new();
            for field in self.present(fields) {
                match &field.val {
                    Val::Table(sub) if self.rng.below(3) == 0 => headers.push((field.key, sub)),
                    _ => keys.push(field),
                }
            }
            self.rng.shuffle(&mut keys);
            for field in keys {
                match &field.val {
                    Val::Table(sub) if self.rng.coin() => self.dotted(&[field.key], sub, names),
                    val => {
                        let key = self.key(field.key);
                        self.out.push_str(&key);
                        self.equals();
                        let value = self.value(val, names);
                        self.out.push_str(&value);
                        self.end_line();
                    }
                }
            }
            self.rng.shuffle(&mut headers);
            for (key, sub) in headers {
                self.used.insert("subtable header");
                let mut sub_path = path.to_vec();
                sub_path.push(key);
                self.comment_lines();
                let header = self.path(&sub_path);
                let _ = write!(self.out, "[{header}]");
                self.end_line();
                self.body(&sub_path, sub, names);
            }
        }

        fn dotted(&mut self, prefix: &[&'static str], fields: &[Field], names: &[&str]) {
            self.used.insert("dotted keys");
            let mut present = self.present(fields);
            self.rng.shuffle(&mut present);
            for field in present {
                let mut path = prefix.to_vec();
                path.push(field.key);
                match &field.val {
                    Val::Table(sub) if self.rng.coin() => self.dotted(&path, sub, names),
                    val => {
                        let key = self.path(&path);
                        self.out.push_str(key.trim());
                        self.equals();
                        let value = self.value(val, names);
                        self.out.push_str(&value);
                        self.end_line();
                    }
                }
            }
        }

        /// The fields to write: defaults are sometimes left out.
        fn present<'a>(&mut self, fields: &'a [Field]) -> Vec<&'a Field> {
            let mut present = Vec::new();
            for field in fields {
                if field.default && self.rng.coin() {
                    self.used.insert("omitted default");
                } else {
                    if field.default {
                        self.used.insert("written default");
                    }
                    present.push(field);
                }
            }
            present
        }

        fn value(&mut self, val: &Val, names: &[&str]) -> String {
            match val {
                Val::Str(text) => self.string(text),
                Val::Int(n) => self.int(*n),
                Val::Bool(b) => b.to_string(),
                Val::List(items) => self.array(items),
                Val::Set(items) => {
                    let mut items = items.to_vec();
                    self.rng.shuffle(&mut items);
                    self.array(&items)
                }
                Val::Atom(pred, terms) => self.atom(pred, terms, names),
                Val::Table(fields) => {
                    self.used.insert("inline table");
                    let mut present = self.present(fields);
                    self.rng.shuffle(&mut present);
                    let mut out = String::from("{");
                    for (at, field) in present.into_iter().enumerate() {
                        out.push_str(if at == 0 { " " } else { ", " });
                        let key = self.key(field.key);
                        let value = self.value(&field.val, names);
                        let _ = write!(out, "{key} = {value}");
                    }
                    out.push_str(" }");
                    out
                }
            }
        }

        fn string(&mut self, text: &str) -> String {
            match self.rng.below(4) {
                0 => {
                    self.used.insert("literal string");
                    format!("'{text}'")
                }
                1 => {
                    self.used.insert("unicode escape");
                    let at = self.rng.below(text.chars().count());
                    let long = self.rng.coin();
                    let mut out = String::from("\"");
                    for (index, c) in text.chars().enumerate() {
                        match (index == at, long) {
                            (true, false) => {
                                let _ = write!(out, "\\u{:04X}", u32::from(c));
                            }
                            (true, true) => {
                                let _ = write!(out, "\\U{:08x}", u32::from(c));
                            }
                            (false, _) => out.push(c),
                        }
                    }
                    out.push('"');
                    out
                }
                _ => format!("\"{text}\""),
            }
        }

        fn int(&mut self, n: u64) -> String {
            match self.rng.below(5) {
                0 => {
                    self.used.insert("explicit plus");
                    format!("+{n}")
                }
                1 => {
                    self.used.insert("hexadecimal");
                    format!("0x{n:X}")
                }
                2 => {
                    self.used.insert("octal");
                    format!("0o{n:o}")
                }
                3 => {
                    self.used.insert("binary");
                    format!("0b{n:b}")
                }
                _ => n.to_string(),
            }
        }

        fn array(&mut self, items: &[&str]) -> String {
            if items.is_empty() {
                return if self.rng.coin() { "[]" } else { "[ ]" }.to_owned();
            }
            let mut out = String::from("[");
            if self.rng.coin() {
                self.used.insert("multi-line array");
                for item in items {
                    let item = self.string(item);
                    let _ = write!(out, "\n  {item},");
                    if self.rng.coin() {
                        out.push_str("  # entry, with ] and , inside");
                    }
                }
                out.push_str("\n]");
            } else {
                for (at, item) in items.iter().enumerate() {
                    if at > 0 {
                        out.push(',');
                    }
                    if self.rng.coin() {
                        out.push(' ');
                    }
                    let item = self.string(item);
                    out.push_str(&item);
                }
                if self.rng.coin() {
                    self.used.insert("trailing comma");
                    out.push(',');
                }
                out.push(']');
            }
            out
        }

        fn atom(&mut self, pred: &str, terms: &[T], names: &[&str]) -> String {
            let mut out = String::from("\"");
            out.push_str(self.space());
            out.push_str(pred);
            out.push_str(self.space());
            out.push('(');
            for (at, term) in terms.iter().enumerate() {
                if at > 0 {
                    out.push(',');
                }
                out.push_str(self.space());
                match term {
                    T::Var(index) => out.push_str(names[*index]),
                    T::Const(action) => {
                        let quote = if self.rng.coin() {
                            self.used.insert("escaped quote");
                            "\\u0027"
                        } else {
                            "'"
                        };
                        let _ = write!(out, "{quote}{action}{quote}");
                    }
                }
                out.push_str(self.space());
            }
            out.push(')');
            out.push_str(self.space());
            out.push('"');
            out
        }

        fn space(&mut self) -> &'static str {
            match self.rng.below(6) {
                0 => " ",
                1 => "  ",
                2 => {
                    self.used.insert("tab in atom");
                    "\\t"
                }
                _ => "",
            }
        }

        fn key(&mut self, key: &str) -> String {
            match self.rng.below(5) {
                0 => {
                    self.used.insert("quoted key");
                    format!("\"{key}\"")
                }
                1 => {
                    self.used.insert("literal key");
                    format!("'{key}'")
                }
                _ => key.to_owned(),
            }
        }

        /// A dotted key or header path, with optional spaces around it and the dots.
        fn path(&mut self, keys: &[&str]) -> String {
            let mut out = String::new();
            if self.rng.below(4) == 0 {
                out.push(' ');
            }
            for (at, key) in keys.iter().enumerate() {
                if at > 0 {
                    out.push_str(if self.rng.below(4) == 0 { " . " } else { "." });
                }
                let key = self.key(key);
                out.push_str(&key);
            }
            if self.rng.below(4) == 0 {
                out.push(' ');
            }
            out
        }

        fn equals(&mut self) {
            let spelling = ["=", " = ", "  =  ", " =", "= ", "\t=\t"][self.rng.below(6)];
            self.out.push_str(spelling);
        }

        fn end_line(&mut self) {
            if self.rng.below(4) == 0 {
                self.used.insert("comment");
                self.out
                    .push_str("  # schema_version = 1, [[guard]], \"quoted\"");
            }
            self.out.push('\n');
            if self.rng.below(4) == 0 {
                self.out.push('\n');
            }
        }

        fn comment_lines(&mut self) {
            for _ in 0..self.rng.below(3) {
                self.used.insert("comment");
                self.out.push_str(if self.rng.coin() {
                    "\n"
                } else {
                    "# [[sink]] not a header\n"
                });
            }
        }
    }

    fn rich() -> Policy {
        accepted(RICH)
    }

    /// The compact canonical document and version of [`RICH`], computed once.
    fn rich_expected() -> &'static (String, ContentDigest) {
        static EXPECTED: OnceLock<(String, ContentDigest)> = OnceLock::new();
        EXPECTED.get_or_init(|| {
            let policy = rich();
            (compact(&policy), *policy.version())
        })
    }

    #[test]
    fn the_rich_policy_uses_every_section() {
        let policy = rich();
        assert_eq!(policy.entrypoints().len(), 2);
        assert_eq!(policy.guards().len(), 3);
        assert_eq!(policy.implications().len(), 3);
        assert_eq!(policy.loaders().len(), 1);
        assert_eq!(policy.non_guards().len(), 2);
        assert_eq!(policy.sinks().len(), 2);
        assert_eq!(policy.predicates().len(), 8);
        assert_eq!(policy.context_unsupported_rules().len(), 5);
    }

    #[test]
    fn the_renderer_varies_every_choice() {
        let model = rich_model();
        let expected = rich();
        let mut texts = BTreeSet::new();
        let mut used_by: BTreeMap<&str, usize> = BTreeMap::new();
        for seed in 0..64 {
            let (text, used) = Renderer::render(seed, &model);
            assert_eq!(accepted(&text).version(), expected.version(), "{text}");
            for feature in used {
                *used_by.entry(feature).or_default() += 1;
            }
            texts.insert(text);
        }
        assert_eq!(texts.len(), 64, "every seed gives a different text");
        let features = [
            "binary",
            "comment",
            "dotted keys",
            "escaped quote",
            "explicit plus",
            "hexadecimal",
            "inline table",
            "interleaved sections",
            "literal key",
            "literal string",
            "multi-line array",
            "octal",
            "omitted default",
            "omitted default block",
            "quoted key",
            "renamed variables",
            "subtable header",
            "tab in atom",
            "trailing comma",
            "unicode escape",
            "written default",
            "written default block",
        ];
        for feature in features {
            let count = used_by.get(feature).copied().unwrap_or(0);
            assert!(count > 0, "no rendering used {feature:?}");
        }
        for feature in [
            "interleaved sections",
            "omitted default block",
            "written default block",
        ] {
            let count = used_by.get(feature).copied().unwrap_or(0);
            assert!(count < 64, "every rendering used {feature:?}");
        }
        assert_eq!(used_by.len(), features.len(), "{used_by:?}");
    }

    proptest! {
        #![proptest_config(proptest_config())]

        /// Key order, rule order, section interleaving, quoting, escapes, integer bases,
        /// table spellings, comments, whitespace, variable names, and written or omitted
        /// defaults never change the canonical document or the version.
        #[test]
        fn prop_every_rendering_of_a_policy_has_one_version(seed in any::<u64>()) {
            let (expected_compact, expected_version) = rich_expected();
            let (text, _) = Renderer::render(seed, &rich_model());
            let policy = match parse(&text) {
                Ok(policy) => policy,
                Err(error) => return Err(TestCaseError::fail(format!("{error}\n{text}"))),
            };
            prop_assert_eq!(&compact(&policy), expected_compact, "{}", text);
            prop_assert_eq!(policy.version(), expected_version);
        }
    }
}

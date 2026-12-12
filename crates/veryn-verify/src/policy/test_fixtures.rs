//! Synthetic policy documents shared by the policy tests. All inert text; nothing here
//! is executed or refers to a real system.

use super::{Policy, PolicyError, parse};

/// The §6.2 policy of IMPLEMENTATION_PLAN.md (fixture `f03_alt_branch_join`), copied
/// byte for byte, comments included.
pub(super) const PLAN_6_2: &str = r#"# fixtures/ts/f03_alt_branch_join/policy.toml   [Proposal: Phase A subset of .veryn/policy.toml]
schema_version = 0

[[entrypoint]]
match = { file = "src/workspace.ts", export = "updateWorkspace" }
principal = "param:0"                 # role of the entry function's parameter

[[guard]]
callee = { import = "./auth", name = "requireServiceWrite" }
kind = "async_throws"                 # promise rejects on deny; the fact holds only after awaiting it
establishes = { pred = "ServiceWrite", args = ["arg:0", "arg:1"] }   # roles of the guard call's arguments

[[guard]]
callee = { import = "./auth", name = "requireWorkspaceAdmin" }
kind = "async_throws"
establishes = { pred = "WorkspaceAdmin", args = ["arg:0", "arg:1"] }

[[implies]]
from = "ServiceWrite(p, r)"
to = "Allowed(p, 'update', r)"

[[implies]]
from = "WorkspaceAdmin(p, r)"
to = "Allowed(p, 'update', r)"

[[predicate]]                         # predicates without an entry use the default set (§7.5)
name = "WorkspaceAdmin"
invalidated_by = ["field_write", "alias_mutation", "await"]

[[loader]]                            # [Proposal] lets binding prove ws.id == wsId
callee = { import = "./db", name = "db", method = "loadWorkspace" }
returns_row = { table = "workspaces", key_arg = 0 }

[[sink]]
callee = { import = "./db", name = "db", method = "query" }
sql_arg = 0
params_arg = 1
dialect = "postgres"

[sink.tables.workspaces]              # subtable of the last [[sink]] entry
key = "id"
action_for = { UPDATE = "update", DELETE = "delete" }
"#;

/// The CP1b policy of IMPLEMENTATION_PLAN.md §10, without its explicit-form `[[sink]]`
/// (CP1a's), which is [`CP01_EXPLICIT_SINK`].
pub(crate) const CP01_WITHOUT_SINK: &str = r#"schema_version = 0

[[entrypoint]]
match = { file = "src/workspace.ts", export = "renameJoin" }
principal = "param:0"

[[entrypoint]]
match = { file = "src/workspace.ts", export = "renameWrongResource" }
principal = "param:0"

[[entrypoint]]
match = { file = "src/workspace.ts", export = "renameDynamic" }
principal = "param:0"

[[guard]]
callee = { import = "./auth", name = "requireServiceWrite" }
kind = "async_throws"
establishes = { pred = "ServiceWrite", args = ["arg:0", "arg:1"] }

[[guard]]
callee = { import = "./auth", name = "requireWorkspaceAdmin" }
kind = "async_throws"
establishes = { pred = "WorkspaceAdmin", args = ["arg:0", "arg:1"] }

[[implies]]
from = "ServiceWrite(p, r)"
to = "Allowed(p, 'update', r)"

[[implies]]
from = "WorkspaceAdmin(p, r)"
to = "Allowed(p, 'update', r)"

[[non_guard]]
callee = { import = "./db", name = "loadWorkspace" }
pure = true
"#;

/// The explicit-form sink of the CP1b policy.
pub(crate) const CP01_EXPLICIT_SINK: &str = r#"
[[sink]]                                  # explicit form: no SQL
callee = { import = "./db", name = "saveWorkspace" }
action = "update"
resource = "arg:0"
"#;

/// Parses `text`, which must be valid.
pub(super) fn accepted(text: &str) -> Policy {
    match parse(text) {
        Ok(policy) => policy,
        Err(error) => panic!("expected the policy to parse, got {error:?}\n{text}"),
    }
}

/// Parses `text`, which must be rejected.
pub(super) fn rejected(text: &str) -> PolicyError {
    match parse(text) {
        Ok(_) => panic!("expected the policy to be rejected\n{text}"),
        Err(error) => error,
    }
}

/// [`PLAN_6_2`] with the single occurrence of `old` replaced by `new`. Asserts that the
/// unmutated base parses, so a rejection is caused by the mutation alone.
pub(super) fn plan_with(old: &str, new: &str) -> String {
    accepted(PLAN_6_2);
    assert_eq!(
        PLAN_6_2.matches(old).count(),
        1,
        "{old:?} must occur exactly once in the base policy"
    );
    PLAN_6_2.replacen(old, new, 1)
}

/// [`PLAN_6_2`] followed by `extra`, which must start with a table header. Asserts that
/// the unmutated base parses.
pub(super) fn plan_plus(extra: &str) -> String {
    accepted(PLAN_6_2);
    assert!(
        extra.trim_start().starts_with('['),
        "append whole tables only"
    );
    format!("{PLAN_6_2}\n{extra}")
}

/// The base error, with the mutation applied by `plan_with`.
pub(super) fn plan_error(old: &str, new: &str) -> PolicyError {
    rejected(&plan_with(old, new))
}

/// Shorthand for an owned string in expected payloads.
pub(super) fn s(text: &str) -> String {
    text.to_owned()
}

//! Step 2: check the rules against each other and build the [`Policy`]
//! (IMPLEMENTATION_PLAN.md §7.5 "Validation").
//!
//! Checks run in this order, and the first failure is reported:
//! 1. Duplicate rules, section by section in document order ([`PolicyError::DuplicateRule`]).
//! 2. Callees matched by rules in two sections ([`PolicyError::OverlappingCallee`]).
//! 3. Each guard, in order: `ret` only in `returns_checked` guards, `ret` present in
//!    them, argument roles below the declared `arity`, the predicate's arity, and a
//!    constant action for `Allowed`.
//! 4. Loader and sink argument indices below their declared `arity`.
//! 5. Each implication, in order, `from` then `to`: the predicate is defined, its arity
//!    matches, action positions hold constants and other positions hold variables. Then
//!    every variable of `to` occurs in `from`.
//! 6. Each `[[predicate]]` entry names a defined predicate.
//! 7. No cycle in the predicate graph of the implications.
//!
//! A predicate is defined if it is built in or some guard establishes it (§7.5). One
//! used only in `[[implies]]` or `[[predicate]]` is undefined. A guard-established
//! predicate's arity is the length of the first guard's `args`; built-in arities are
//! fixed ([`BuiltinPredicate::arity`]).

use std::collections::{BTreeMap, BTreeSet};

use veryn_core::canon::{ToCanonical, to_compact_string};
use veryn_core::id::ContentDigest;
use veryn_core::ir::Callee;

use super::model::{
    ArgRole, Atom, BuiltinPredicate, CalleePattern, GuardKind, Implication, Loader, Policy,
    PredicateInfo, RowReturn, Term, Trigger, action_position,
};
use super::parse::{Document, Located, SinkRule};
use super::{PolicyError, digest};

type Result<T> = std::result::Result<T, PolicyError>;

/// Checks `document` and builds the validated, canonically ordered policy.
pub(super) fn validate(document: Document) -> Result<Policy> {
    let arities = check(&document, |pattern| Key::Import(pattern.clone()))?;
    Ok(build(document, &arities))
}

// A module hint cannot distinguish two syntax observations.
#[derive(PartialOrd, Ord, PartialEq, Eq)]
pub(super) enum Key {
    Import(CalleePattern),
    Syntax(veryn_lang::universal::Grammar, String),
}

type KeyOf<C> = fn(&C) -> Key;

fn sink_key<C>(rule: &SinkRule<C>, key: KeyOf<C>) -> Key {
    match rule {
        SinkRule::Sql(s) => Key::Import(s.callee.clone()),
        SinkRule::Explicit(s) => key(&s.callee),
    }
}

pub(super) fn check<C>(document: &Document<C>, key: KeyOf<C>) -> Result<BTreeMap<String, u32>> {
    check_duplicates(document, key)?;
    check_overlapping_callees(document, key)?;
    let arities = check_guards(document)?;
    check_argument_ranges(document)?;
    check_implications(document, &arities)?;
    check_predicate_entries(document, &arities)?;
    check_cycles(document)?;
    Ok(arities)
}

// ---- 1. duplicates -----------------------------------------------------------------

/// The first rule whose key equals an earlier rule's key.
fn first_duplicate<T, K: Ord>(rules: &[Located<T>], key: impl Fn(&T) -> K) -> Result<()> {
    let mut seen: BTreeMap<K, &str> = BTreeMap::new();
    for rule in rules {
        if let Some(first) = seen.insert(key(&rule.rule), &rule.at) {
            return Err(PolicyError::DuplicateRule {
                first: first.to_owned(),
                second: rule.at.clone(),
            });
        }
    }
    Ok(())
}

fn check_duplicates<C>(document: &Document<C>, key: KeyOf<C>) -> Result<()> {
    first_duplicate(&document.entrypoint, |rule| {
        (rule.file.clone(), rule.target.clone(), rule.disambiguator)
    })?;
    first_duplicate(&document.guard, |rule| key(&rule.callee))?;
    first_duplicate(&document.implies, |rule| {
        let (from, to) = rename_variables(&rule.from, &rule.to);
        (from, to)
    })?;
    first_duplicate(&document.predicate, |rule| rule.name.clone())?;
    first_duplicate(&document.loader, |rule| rule.callee.clone())?;
    first_duplicate(&document.non_guard, |rule| rule.callee.clone())?;
    first_duplicate(&document.sink, |rule| sink_key(rule, key))?;
    Ok(())
}

// ---- 2. overlapping callees --------------------------------------------------------

fn check_overlapping_callees<C>(document: &Document<C>, key: KeyOf<C>) -> Result<()> {
    let callees = document
        .guard
        .iter()
        .map(|r| (key(&r.rule.callee), &r.at))
        .chain(
            document
                .loader
                .iter()
                .map(|r| (Key::Import(r.rule.callee.clone()), &r.at)),
        )
        .chain(
            document
                .non_guard
                .iter()
                .map(|r| (Key::Import(r.rule.callee.clone()), &r.at)),
        )
        .chain(
            document
                .sink
                .iter()
                .map(|r| (sink_key(&r.rule, key), &r.at)),
        );
    let mut seen: BTreeMap<Key, &String> = BTreeMap::new();
    for (callee, at) in callees {
        if let Some(first) = seen.get(&callee) {
            return Err(PolicyError::OverlappingCallee {
                callee: match callee {
                    Key::Import(pattern) => pattern.to_string(),
                    Key::Syntax(grammar, name) => format!("{}:{name}", grammar.id()),
                },
                first: (*first).clone(),
                second: at.clone(),
            });
        }
        seen.insert(callee, at);
    }
    Ok(())
}

// ---- 3. guards ---------------------------------------------------------------------

/// Checks every guard and returns the arity of every defined predicate.
fn check_guards<C>(document: &Document<C>) -> Result<BTreeMap<String, u32>> {
    let mut arities: BTreeMap<String, u32> = BuiltinPredicate::ALL
        .iter()
        .map(|builtin| (builtin.as_str().to_owned(), builtin.arity()))
        .collect();

    for Located { at, rule } in &document.guard {
        let args_at = format!("{at}.establishes.args");
        let fact = &rule.establishes;

        for (index, role) in fact.args.iter().enumerate() {
            if *role == ArgRole::Ret && rule.kind != GuardKind::ReturnsChecked {
                return Err(PolicyError::ReturnRoleUnavailable {
                    at: format!("{args_at}[{index}]"),
                    kind: rule.kind,
                });
            }
        }
        if rule.kind == GuardKind::ReturnsChecked && !fact.args.contains(&ArgRole::Ret) {
            return Err(PolicyError::ReturnRoleMissing { at: args_at });
        }
        if let Some(arity) = rule.arity {
            for (index, role) in fact.args.iter().enumerate() {
                if let ArgRole::Arg { index: arg, .. } = role
                    && *arg >= arity
                {
                    return Err(PolicyError::RoleOutOfRange {
                        at: format!("{args_at}[{index}]"),
                        role: format!("arg:{arg}"),
                        arity,
                    });
                }
            }
        }

        // The first guard to establish a non-built-in predicate defines its arity.
        let found = count(fact.args.len());
        match arities.get(&fact.pred) {
            Some(&expected) if expected != found => {
                return Err(PolicyError::ArityMismatch {
                    at: format!("{at}.establishes"),
                    name: fact.pred.clone(),
                    expected,
                    found,
                });
            }
            Some(_) => {}
            None => {
                arities.insert(fact.pred.clone(), found);
            }
        }

        // Roles are values, so a guard can never supply an action constant.
        if let Some(position) = action_position(&fact.pred)
            && position < fact.args.len()
        {
            return Err(PolicyError::ActionNotConstant {
                at: format!("{args_at}[{position}]"),
            });
        }
    }
    Ok(arities)
}

/// A length as a `u32` arity. Lengths come from parsed TOML arrays, far below `u32::MAX`;
/// anything larger saturates and then mismatches every real arity.
fn count(length: usize) -> u32 {
    u32::try_from(length).unwrap_or(u32::MAX)
}

// ---- 4. argument ranges ------------------------------------------------------------

fn out_of_range(at: String, index: u32, arity: Option<u32>) -> Result<()> {
    match arity {
        Some(arity) if index >= arity => Err(PolicyError::RoleOutOfRange {
            at,
            role: format!("arg:{index}"),
            arity,
        }),
        _ => Ok(()),
    }
}

fn check_argument_ranges<C>(document: &Document<C>) -> Result<()> {
    for Located { at, rule } in &document.loader {
        out_of_range(
            format!("{at}.returns_row.key_arg"),
            rule.returns_row.key_arg,
            rule.arity,
        )?;
    }
    for Located { at, rule } in &document.sink {
        match rule {
            SinkRule::Sql(rule) => {
                out_of_range(format!("{at}.sql_arg"), rule.sql_arg, rule.arity)?;
                if let Some(params_arg) = rule.params_arg {
                    out_of_range(format!("{at}.params_arg"), params_arg, rule.arity)?;
                }
            }
            SinkRule::Explicit(rule) => {
                if let ArgRole::Arg { index, .. } = rule.resource {
                    out_of_range(format!("{at}.resource"), index, rule.arity)?;
                }
            }
        }
    }
    Ok(())
}

// ---- 5. implications ---------------------------------------------------------------

fn check_atom(atom: &Atom, at: String, arities: &BTreeMap<String, u32>) -> Result<()> {
    let Some(&expected) = arities.get(&atom.pred) else {
        return Err(PolicyError::UndefinedPredicate {
            at,
            name: atom.pred.clone(),
        });
    };
    let found = count(atom.args.len());
    if expected != found {
        return Err(PolicyError::ArityMismatch {
            at,
            name: atom.pred.clone(),
            expected,
            found,
        });
    }
    let action = action_position(&atom.pred);
    for (position, term) in atom.args.iter().enumerate() {
        match term {
            Term::Var(_) if action == Some(position) => {
                return Err(PolicyError::ActionNotConstant { at });
            }
            Term::Const(_) if action != Some(position) => {
                return Err(PolicyError::ConstantOutsideAction {
                    at,
                    position: count(position),
                });
            }
            Term::Var(_) | Term::Const(_) => {}
        }
    }
    Ok(())
}

fn variables(atom: &Atom) -> impl Iterator<Item = &String> {
    atom.args.iter().filter_map(|term| match term {
        Term::Var(name) => Some(name),
        Term::Const(_) => None,
    })
}

fn check_implications<C>(document: &Document<C>, arities: &BTreeMap<String, u32>) -> Result<()> {
    for Located { at, rule } in &document.implies {
        check_atom(&rule.from, format!("{at}.from"), arities)?;
        check_atom(&rule.to, format!("{at}.to"), arities)?;
        let bound: BTreeSet<&String> = variables(&rule.from).collect();
        if let Some(unbound) = variables(&rule.to).find(|name| !bound.contains(name)) {
            return Err(PolicyError::UnboundVariable {
                at: format!("{at}.to"),
                variable: unbound.clone(),
            });
        }
    }
    Ok(())
}

// ---- 6. predicate entries ----------------------------------------------------------

fn check_predicate_entries<C>(
    document: &Document<C>,
    arities: &BTreeMap<String, u32>,
) -> Result<()> {
    for Located { at, rule } in &document.predicate {
        if !arities.contains_key(&rule.name) {
            return Err(PolicyError::UndefinedPredicate {
                at: format!("{at}.name"),
                name: rule.name.clone(),
            });
        }
    }
    Ok(())
}

// ---- 7. cycles ---------------------------------------------------------------------

/// Edges `from` predicate → `to` predicate, and every predicate the rules mention.
fn predicate_graph<'a>(
    rules: impl Iterator<Item = &'a Implication>,
) -> BTreeMap<&'a str, BTreeSet<&'a str>> {
    let mut graph: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for rule in rules {
        graph
            .entry(rule.from.pred.as_str())
            .or_default()
            .insert(rule.to.pred.as_str());
        graph.entry(rule.to.pred.as_str()).or_default();
    }
    graph
}

/// Kahn's algorithm with the smallest ready name first. Returns the rank of every
/// ranked predicate and the predicates left on or behind a cycle.
fn kahn<'a>(
    graph: &BTreeMap<&'a str, BTreeSet<&'a str>>,
) -> (BTreeMap<&'a str, usize>, BTreeSet<&'a str>) {
    let mut indegree: BTreeMap<&str, usize> = graph.keys().map(|&node| (node, 0)).collect();
    for successors in graph.values() {
        for successor in successors {
            if let Some(degree) = indegree.get_mut(successor) {
                *degree += 1;
            }
        }
    }
    let mut ready: BTreeSet<&str> = indegree
        .iter()
        .filter(|&(_, &degree)| degree == 0)
        .map(|(&node, _)| node)
        .collect();
    let mut rank = BTreeMap::new();
    while let Some(node) = ready.pop_first() {
        rank.insert(node, rank.len());
        for successor in graph.get(node).into_iter().flatten() {
            if let Some(degree) = indegree.get_mut(successor) {
                *degree -= 1;
                if *degree == 0 {
                    ready.insert(successor);
                }
            }
        }
    }
    let remaining = graph
        .keys()
        .copied()
        .filter(|node| !rank.contains_key(node))
        .collect();
    (rank, remaining)
}

/// The rank of each predicate in closure order. Only meaningful for an acyclic graph,
/// which validation guarantees.
pub(super) fn predicate_rank(rules: &[Implication]) -> BTreeMap<String, usize> {
    let graph = predicate_graph(rules.iter());
    kahn(&graph)
        .0
        .into_iter()
        .map(|(node, rank)| (node.to_owned(), rank))
        .collect()
}

fn check_cycles<C>(document: &Document<C>) -> Result<()> {
    let graph = predicate_graph(document.implies.iter().map(|r| &r.rule));
    let (_, remaining) = kahn(&graph);
    let Some(&start) = remaining.first() else {
        return Ok(());
    };
    // Every node left after Kahn's algorithm has a predecessor that is also left, so
    // walking predecessors (smallest first) from any of them must revisit a node.
    let mut walk: Vec<&str> = vec![start];
    let mut node = start;
    let cycle = loop {
        let predecessor = remaining
            .iter()
            .copied()
            .find(|candidate| graph.get(candidate).is_some_and(|s| s.contains(node)));
        let Some(predecessor) = predecessor else {
            // Unreachable for a Kahn remainder; report what was walked rather than panic.
            break walk.clone();
        };
        if let Some(seen) = walk.iter().position(|&n| n == predecessor) {
            break walk[seen..].to_vec();
        }
        walk.push(predecessor);
        node = predecessor;
    };
    // `cycle` lists predecessors; reverse it into edge order, then start at the smallest.
    let mut cycle: Vec<String> = cycle.into_iter().rev().map(str::to_owned).collect();
    if let Some(smallest) = cycle
        .iter()
        .enumerate()
        .min_by(|a, b| a.1.cmp(b.1))
        .map(|(index, _)| index)
    {
        cycle.rotate_left(smallest);
    }
    Err(PolicyError::ImplicationCycle { cycle })
}

// ---- build -------------------------------------------------------------------------

/// Renames the variables of an implication to `v0`, `v1`, … in order of first
/// occurrence, `from` first. Two rules that differ only in variable names become equal.
fn rename_variables(from: &Atom, to: &Atom) -> (Atom, Atom) {
    let mut names: BTreeMap<String, String> = BTreeMap::new();
    let mut rename = |atom: &Atom| Atom {
        pred: atom.pred.clone(),
        args: atom
            .args
            .iter()
            .map(|term| match term {
                Term::Var(name) => {
                    let next = format!("v{}", names.len());
                    Term::Var(names.entry(name.clone()).or_insert(next).clone())
                }
                Term::Const(text) => Term::Const(text.clone()),
            })
            .collect(),
    };
    let from = rename(from);
    let to = rename(to);
    (from, to)
}

/// Sorts rules by their compact canonical bytes.
pub(super) fn canonical_order<T: ToCanonical>(rules: Vec<Located<T>>) -> Vec<T> {
    let mut rules: Vec<T> = rules.into_iter().map(|located| located.rule).collect();
    rules.sort_by_cached_key(|rule| to_compact_string(rule));
    rules
}

/// What every loader of a document returns.
pub(super) fn row_tables(loaders: &[Located<Loader>]) -> BTreeMap<Callee, RowReturn> {
    let table = |loader: &Loader| (loader.callee.to_callee(), loader.returns_row.clone());
    loaders.iter().map(|at| table(&at.rule)).collect()
}

fn build(document: Document, arities: &BTreeMap<String, u32>) -> Policy {
    let entries: BTreeMap<String, _> = document
        .predicate
        .into_iter()
        .map(|located| (located.rule.name.clone(), located.rule))
        .collect();
    let predicate = arities
        .iter()
        .map(|(name, &arity)| {
            let (invalidated_by, context) = match entries.get(name) {
                Some(entry) => (entry.invalidated_by.clone(), entry.context.clone()),
                None => (Trigger::default_set(), BTreeSet::new()),
            };
            let info = PredicateInfo {
                arity,
                invalidated_by,
                context,
            };
            (name.clone(), info)
        })
        .collect();

    let implies = document
        .implies
        .into_iter()
        .map(|Located { at, rule }| {
            let (from, to) = rename_variables(&rule.from, &rule.to);
            Located {
                at,
                rule: Implication {
                    from,
                    to,
                    context: rule.context,
                },
            }
        })
        .collect();

    let mut sql = Vec::new();
    let mut explicit = Vec::new();
    for Located { at, rule } in document.sink {
        match rule {
            SinkRule::Sql(rule) => sql.push(Located { at, rule }),
            SinkRule::Explicit(rule) => explicit.push(Located { at, rule }),
        }
    }
    let mut policy = Policy {
        entrypoint: canonical_order(document.entrypoint),
        guard: canonical_order(document.guard),
        implies: canonical_order(implies),
        predicate,
        loader_declared: !document.loader.is_empty(),
        row_tables: row_tables(&document.loader),
        loader: canonical_order(document.loader),
        non_guard: canonical_order(document.non_guard),
        sink: canonical_order(sql),
        explicit: canonical_order(explicit),
        version: ContentDigest::from_bytes([0; 32]),
    };
    policy.version = digest::version(&policy);
    policy
}

#[cfg(test)]
mod tests {
    use super::super::PolicyError::*;
    use super::super::model::GuardKind;
    use super::super::test_fixtures::{
        PLAN_6_2, accepted, plan_error, plan_plus, plan_with, rejected, s,
    };

    const SERVICE_ARGS: &str = r#"{ pred = "ServiceWrite", args = ["arg:0", "arg:1"] }"#;
    const SERVICE_FROM: &str = r#"from = "ServiceWrite(p, r)""#;
    const SERVICE_TO: &str =
        "to = \"Allowed(p, 'update', r)\"\n\n[[implies]]\nfrom = \"WorkspaceAdmin";

    // ---- 1. duplicates -------------------------------------------------------------

    #[test]
    fn duplicate_guard_callee_is_rejected() {
        let error = rejected(&plan_plus(
            "[[guard]]\ncallee = { import = \"./auth\", name = \"requireServiceWrite\" }\nkind = \"throws\"\nestablishes = { pred = \"ServiceWrite\", args = [\"arg:0\", \"arg:1\"] }\n",
        ));
        assert_eq!(
            error,
            DuplicateRule {
                first: s("guard[0]"),
                second: s("guard[2]"),
            }
        );
    }

    #[test]
    fn duplicate_implication_up_to_variable_renaming_is_rejected() {
        let error = rejected(&plan_plus(
            "[[implies]]\nfrom = \"WorkspaceAdmin(user, ws)\"\nto = \"Allowed(user,'update',ws)\"\n",
        ));
        assert_eq!(
            error,
            DuplicateRule {
                first: s("implies[1]"),
                second: s("implies[2]"),
            }
        );
    }

    #[test]
    fn every_section_rejects_duplicates() {
        let cases = [
            (
                "[[entrypoint]]\nmatch = { file = \"src/workspace.ts\", export = \"updateWorkspace\" }\nprincipal = \"param:1\"\n",
                "entrypoint[0]",
                "entrypoint[1]",
            ),
            (
                "[[predicate]]\nname = \"WorkspaceAdmin\"\ninvalidated_by = []\n",
                "predicate[0]",
                "predicate[1]",
            ),
            (
                "[[loader]]\ncallee = { import = \"./db\", name = \"db\", method = \"loadWorkspace\" }\nreturns_row = { table = \"workspaces\", key_arg = 1 }\n",
                "loader[0]",
                "loader[1]",
            ),
            (
                "[[non_guard]]\ncallee = { import = \"./x\", name = \"f\" }\n[[non_guard]]\ncallee = { import = \"./x\", name = \"f\" }\npure = true\n",
                "non_guard[0]",
                "non_guard[1]",
            ),
            (
                "[[sink]]\ncallee = { import = \"./db\", name = \"db\", method = \"query\" }\nsql_arg = 1\nparams_arg = 2\ndialect = \"sqlite\"\n[sink.tables.t]\nkey = \"id\"\naction_for = { DELETE = \"delete\" }\n",
                "sink[0]",
                "sink[1]",
            ),
        ];
        for (extra, first, second) in cases {
            assert_eq!(
                rejected(&plan_plus(extra)),
                DuplicateRule {
                    first: s(first),
                    second: s(second),
                },
                "{extra}"
            );
        }
    }

    #[test]
    fn same_function_named_by_export_and_by_symbol_is_not_a_duplicate() {
        accepted(&plan_plus(
            "[[entrypoint]]\nmatch = { file = \"src/workspace.ts\", symbol = \"updateWorkspace\" }\nprincipal = \"param:0\"\n",
        ));
    }

    // ---- 2. overlapping callees ----------------------------------------------------

    #[test]
    fn a_callee_matched_by_two_sections_is_rejected() {
        let error = rejected(&plan_plus(
            "[[non_guard]]\ncallee = { import = \"./auth\", name = \"requireServiceWrite\" }\npure = true\n",
        ));
        assert_eq!(
            error,
            OverlappingCallee {
                callee: s("import(\"./auth\").requireServiceWrite"),
                first: s("guard[0]"),
                second: s("non_guard[0]"),
            }
        );
        let error = rejected(&plan_with(
            r#"name = "db", method = "query""#,
            r#"name = "db", method = "loadWorkspace""#,
        ));
        assert_eq!(
            error,
            OverlappingCallee {
                callee: s("import(\"./db\").db.loadWorkspace"),
                first: s("loader[0]"),
                second: s("sink[0]"),
            }
        );
    }

    #[test]
    fn callees_differing_only_in_method_do_not_overlap() {
        accepted(&plan_plus(
            "[[non_guard]]\ncallee = { import = \"./db\", name = \"db\" }\n",
        ));
    }

    // ---- 3. guards -----------------------------------------------------------------

    #[test]
    fn ret_needs_a_returns_checked_guard() {
        let error = plan_error(
            SERVICE_ARGS,
            r#"{ pred = "ServiceWrite", args = ["arg:0", "ret"] }"#,
        );
        assert_eq!(
            error,
            ReturnRoleUnavailable {
                at: s("guard[0].establishes.args[1]"),
                kind: GuardKind::AsyncThrows,
            }
        );
    }

    #[test]
    fn a_returns_checked_guard_must_mention_ret() {
        let text = plan_with(
            "kind = \"async_throws\"                 # promise",
            "kind = \"returns_checked\"                 # promise",
        );
        assert_eq!(
            rejected(&text),
            ReturnRoleMissing {
                at: s("guard[0].establishes.args"),
            }
        );
        let checked = text.replace(
            SERVICE_ARGS,
            r#"{ pred = "ServiceWrite", args = ["arg:0", "ret"] }"#,
        );
        let policy = accepted(&checked);
        assert_eq!(policy.guards()[0].kind, GuardKind::ReturnsChecked);
    }

    #[test]
    fn arg_9_on_a_two_argument_guard_is_out_of_range() {
        let error = plan_error(
            SERVICE_ARGS,
            "{ pred = \"ServiceWrite\", args = [\"arg:0\", \"arg:9\"] }\narity = 2",
        );
        assert_eq!(
            error,
            RoleOutOfRange {
                at: s("guard[0].establishes.args[1]"),
                role: s("arg:9"),
                arity: 2,
            }
        );
        // The same role is in range for a ten-argument guard, and a field of an argument
        // is checked by the argument's index.
        accepted(&plan_with(
            SERVICE_ARGS,
            "{ pred = \"ServiceWrite\", args = [\"arg:0\", \"arg:9\"] }\narity = 10",
        ));
        assert_eq!(
            plan_error(
                SERVICE_ARGS,
                "{ pred = \"ServiceWrite\", args = [\"arg:2.id\", \"arg:1\"] }\narity = 2",
            ),
            RoleOutOfRange {
                at: s("guard[0].establishes.args[0]"),
                role: s("arg:2"),
                arity: 2,
            }
        );
    }

    #[test]
    fn without_a_declared_arity_argument_positions_are_left_to_the_call_site() {
        accepted(&plan_with(
            SERVICE_ARGS,
            r#"{ pred = "ServiceWrite", args = ["arg:0", "arg:9"] }"#,
        ));
    }

    #[test]
    fn guard_arity_must_match_the_predicate() {
        // A built-in.
        assert_eq!(
            plan_error(
                SERVICE_ARGS,
                r#"{ pred = "Authenticated", args = ["arg:0", "arg:1"] }"#
            ),
            ArityMismatch {
                at: s("guard[0].establishes"),
                name: s("Authenticated"),
                expected: 1,
                found: 2,
            }
        );
        // A predicate the first guard defined.
        assert_eq!(
            rejected(&plan_plus(
                "[[guard]]\ncallee = { import = \"./auth\", name = \"requireOther\" }\nkind = \"throws\"\nestablishes = { pred = \"ServiceWrite\", args = [\"arg:0\"] }\n",
            )),
            ArityMismatch {
                at: s("guard[2].establishes"),
                name: s("ServiceWrite"),
                expected: 2,
                found: 1,
            }
        );
    }

    #[test]
    fn a_guard_cannot_supply_the_action_of_allowed() {
        assert_eq!(
            plan_error(
                SERVICE_ARGS,
                r#"{ pred = "Allowed", args = ["arg:0", "arg:1", "arg:2"] }"#,
            ),
            ActionNotConstant {
                at: s("guard[0].establishes.args[1]"),
            }
        );
    }

    // ---- 4. loader and sink ranges -------------------------------------------------

    #[test]
    fn loader_and_sink_indices_must_be_below_their_arity() {
        assert_eq!(
            plan_error(
                "returns_row = { table = \"workspaces\", key_arg = 0 }",
                "returns_row = { table = \"workspaces\", key_arg = 0 }\narity = 0",
            ),
            RoleOutOfRange {
                at: s("loader[0].returns_row.key_arg"),
                role: s("arg:0"),
                arity: 0,
            }
        );
        assert_eq!(
            plan_error("params_arg = 1\n", "params_arg = 1\narity = 1\n"),
            RoleOutOfRange {
                at: s("sink[0].params_arg"),
                role: s("arg:1"),
                arity: 1,
            }
        );
        assert_eq!(
            plan_error("sql_arg = 0\n", "sql_arg = 3\narity = 3\n"),
            RoleOutOfRange {
                at: s("sink[0].sql_arg"),
                role: s("arg:3"),
                arity: 3,
            }
        );
        accepted(&plan_with(
            "params_arg = 1\n",
            "params_arg = 1\narity = 2\n",
        ));
    }

    // ---- 5. implications -----------------------------------------------------------

    #[test]
    fn an_implication_over_an_unknown_predicate_is_undefined() {
        assert_eq!(
            plan_error(SERVICE_FROM, r#"from = "ServiceRead(p, r)""#),
            UndefinedPredicate {
                at: s("implies[0].from"),
                name: s("ServiceRead"),
            }
        );
    }

    #[test]
    fn a_predicate_only_derived_by_implications_is_undefined() {
        assert_eq!(
            rejected(&plan_plus(
                "[[implies]]\nfrom = \"WorkspaceAdmin(p, r)\"\nto = \"WorkspaceMember(p, r)\"\n",
            )),
            UndefinedPredicate {
                at: s("implies[2].to"),
                name: s("WorkspaceMember"),
            }
        );
    }

    #[test]
    fn implication_arity_must_match_the_predicate() {
        assert_eq!(
            plan_error(SERVICE_FROM, r#"from = "ServiceWrite(p)""#),
            ArityMismatch {
                at: s("implies[0].from"),
                name: s("ServiceWrite"),
                expected: 2,
                found: 1,
            }
        );
        assert_eq!(
            plan_error(
                SERVICE_TO,
                "to = \"Allowed(p, r)\"\n\n[[implies]]\nfrom = \"WorkspaceAdmin"
            ),
            ArityMismatch {
                at: s("implies[0].to"),
                name: s("Allowed"),
                expected: 3,
                found: 2,
            }
        );
    }

    #[test]
    fn the_action_of_allowed_must_be_a_constant() {
        assert_eq!(
            plan_error(
                SERVICE_TO,
                "to = \"Allowed(p, r, r)\"\n\n[[implies]]\nfrom = \"WorkspaceAdmin",
            ),
            ActionNotConstant {
                at: s("implies[0].to"),
            }
        );
    }

    #[test]
    fn constants_are_only_allowed_in_the_action_position() {
        assert_eq!(
            plan_error(
                SERVICE_TO,
                "to = \"Allowed('admin', 'update', r)\"\n\n[[implies]]\nfrom = \"WorkspaceAdmin",
            ),
            ConstantOutsideAction {
                at: s("implies[0].to"),
                position: 0,
            }
        );
        assert_eq!(
            plan_error(SERVICE_FROM, r#"from = "ServiceWrite(p, 'r')""#),
            ConstantOutsideAction {
                at: s("implies[0].from"),
                position: 1,
            }
        );
    }

    #[test]
    fn every_variable_of_to_must_occur_in_from() {
        assert_eq!(
            plan_error(
                SERVICE_TO,
                "to = \"Allowed(p, 'update', q)\"\n\n[[implies]]\nfrom = \"WorkspaceAdmin",
            ),
            UnboundVariable {
                at: s("implies[0].to"),
                variable: s("q"),
            }
        );
    }

    // ---- 6. predicate entries ------------------------------------------------------

    #[test]
    fn a_predicate_entry_must_name_a_defined_predicate() {
        assert_eq!(
            plan_error(r#"name = "WorkspaceAdmin""#, r#"name = "WorkspaceOwner""#),
            UndefinedPredicate {
                at: s("predicate[0].name"),
                name: s("WorkspaceOwner"),
            }
        );
        // Built-ins are defined, so they may be configured.
        accepted(&plan_plus(
            "[[predicate]]\nname = \"Equal\"\ninvalidated_by = [\"await\"]\n",
        ));
    }

    // ---- 7. cycles -----------------------------------------------------------------

    #[test]
    fn an_implication_cycle_is_rejected() {
        let error = rejected(&plan_plus(
            "[[implies]]\nfrom = \"Allowed(p, 'update', r)\"\nto = \"WorkspaceAdmin(p, r)\"\n",
        ));
        assert_eq!(
            error,
            ImplicationCycle {
                cycle: vec![s("Allowed"), s("WorkspaceAdmin")],
            }
        );
    }

    #[test]
    fn a_self_loop_is_a_cycle_even_between_different_actions() {
        let error = rejected(&plan_plus(
            "[[implies]]\nfrom = \"Allowed(p, 'admin', r)\"\nto = \"Allowed(p, 'update', r)\"\n",
        ));
        assert_eq!(
            error,
            ImplicationCycle {
                cycle: vec![s("Allowed")],
            }
        );
    }

    #[test]
    fn a_longer_cycle_is_reported_in_edge_order_from_its_smallest_predicate() {
        // Guards define C, B, and A; the rules form C -> A -> B -> C, plus B -> Allowed
        // feeding off the cycle. Listed out of order on purpose.
        let text = "schema_version = 0\n\
            [[guard]]\ncallee = { import = \"./g\", name = \"c\" }\nkind = \"throws\"\nestablishes = { pred = \"C\", args = [\"arg:0\"] }\n\
            [[guard]]\ncallee = { import = \"./g\", name = \"b\" }\nkind = \"throws\"\nestablishes = { pred = \"B\", args = [\"arg:0\"] }\n\
            [[guard]]\ncallee = { import = \"./g\", name = \"a\" }\nkind = \"throws\"\nestablishes = { pred = \"A\", args = [\"arg:0\"] }\n\
            [[implies]]\nfrom = \"B(x)\"\nto = \"C(x)\"\n\
            [[implies]]\nfrom = \"C(x)\"\nto = \"A(x)\"\n\
            [[implies]]\nfrom = \"B(x)\"\nto = \"Allowed(x, 'read', x)\"\n\
            [[implies]]\nfrom = \"A(x)\"\nto = \"B(x)\"\n";
        assert_eq!(
            rejected(text),
            ImplicationCycle {
                cycle: vec![s("A"), s("B"), s("C")],
            }
        );
    }

    #[test]
    fn closure_order_puts_producers_before_consumers() {
        let text = "schema_version = 0\n\
            [[guard]]\ncallee = { import = \"./g\", name = \"a\" }\nkind = \"throws\"\nestablishes = { pred = \"A\", args = [\"arg:0\", \"arg:1\"] }\n\
            [[guard]]\ncallee = { import = \"./g\", name = \"b\" }\nkind = \"throws\"\nestablishes = { pred = \"B\", args = [\"arg:0\", \"arg:1\"] }\n\
            [[implies]]\nfrom = \"B(p, r)\"\nto = \"Allowed(p, 'read', r)\"\n\
            [[implies]]\nfrom = \"A(p, r)\"\nto = \"B(p, r)\"\n";
        let policy = accepted(text);
        let canonical: Vec<String> = policy
            .implications()
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(
            canonical,
            [
                "A(v0, v1) -> B(v0, v1)",
                "B(v0, v1) -> Allowed(v0, 'read', v1)"
            ]
        );
        let closure: Vec<String> = policy
            .implications_in_closure_order()
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(closure, canonical);

        // Reversed names flip canonical order but not closure order.
        let flipped = text
            .replace("pred = \"A\"", "pred = \"Z\"")
            .replace("\"A(p, r)\"", "\"Z(p, r)\"");
        let policy = accepted(&flipped);
        let canonical: Vec<String> = policy
            .implications()
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(
            canonical,
            [
                "B(v0, v1) -> Allowed(v0, 'read', v1)",
                "Z(v0, v1) -> B(v0, v1)"
            ]
        );
        let closure: Vec<String> = policy
            .implications_in_closure_order()
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(
            closure,
            [
                "Z(v0, v1) -> B(v0, v1)",
                "B(v0, v1) -> Allowed(v0, 'read', v1)"
            ]
        );
    }

    // ---- order of checks -----------------------------------------------------------

    #[test]
    fn the_first_check_in_the_documented_order_is_reported() {
        // An undefined predicate (step 5) and a duplicate guard (step 1): the duplicate wins.
        let text = plan_with(SERVICE_FROM, r#"from = "ServiceRead(p, r)""#)
            + "\n[[guard]]\ncallee = { import = \"./auth\", name = \"requireWorkspaceAdmin\" }\nkind = \"throws\"\nestablishes = { pred = \"WorkspaceAdmin\", args = [\"arg:0\", \"arg:1\"] }\n";
        assert!(matches!(rejected(&text), DuplicateRule { .. }));
        // A cycle (step 7) and an unbound variable (step 5): the variable wins.
        let text = plan_plus(
            "[[implies]]\nfrom = \"Allowed(p, 'update', r)\"\nto = \"WorkspaceAdmin(p, q)\"\n",
        );
        assert!(matches!(rejected(&text), UnboundVariable { .. }));
        assert!(PLAN_6_2.contains(SERVICE_FROM));
    }
}

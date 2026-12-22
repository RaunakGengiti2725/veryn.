//! Policy entries that matched no call. A `[[sink]]` entry without a matched site
//! would otherwise leave a report that reads as complete although nothing was
//! checked for it.
//!
//! The decision should only err toward "unmatched": a wrong "unmatched" costs a false
//! incomplete report, a wrong "matched" is a silent pass. One known gap remains: a site
//! that the engine could not resolve credits the only entry with its last name, also when
//! it is an unrelated call and the import of that entry is misspelled.
use crate::policy::ProjectPolicy;
use std::collections::{BTreeMap, BTreeSet};
use veryn_core::{
    id::SiteKey,
    report::{
        PolicyCallee, Report,
        project::{Observation, SharedFile, UnmatchedPolicyEntry},
    },
};
use veryn_lang::universal::Grammar;

/// A site that no policy entry was matched to: the language of its file, the last name
/// of its callee and, when the engine recorded it, the action of its requirement.
struct Site<'a> {
    language: &'a str,
    name: &'a str,
    action: Option<&'a str>,
}

/// Every sink call that the engine matched, with the policy callee it was matched to.
/// Each of them has a finding or is listed as an unmodeled sink.
fn matched<'a>(
    analysis: Option<&'a Report>,
    shared: &[&'a SharedFile],
) -> BTreeMap<&'a SiteKey, &'a PolicyCallee> {
    analysis
        .into_iter()
        .chain(shared.iter().filter_map(|file| file.report.as_ref()))
        .flat_map(|r| &r.coverage.matched_sinks)
        .collect()
}

fn sites<'a>(
    analysis: Option<&'a Report>,
    shared: &[&'a SharedFile],
    matched: &BTreeMap<&SiteKey, &PolicyCallee>,
) -> Vec<Site<'a>> {
    // A finding of a helper's sink names the calls that lead to it as well.
    let open = |f: &&veryn_core::report::Finding| {
        let site = f.task.obligation.site.clone().with_chain(Vec::new());
        !matched.contains_key(&site)
    };
    let finding = |language: &'a str, f: &'a veryn_core::report::Finding| Site {
        language,
        name: f.task.obligation.site.callee_hint(),
        action: Some(&f.task.obligation.stable_requirement.action),
    };
    let mut out: Vec<Site<'a>> = analysis
        .into_iter()
        .flat_map(|r| &r.obligations)
        .filter(open)
        // The deep report covers TypeScript files only.
        .map(|f| finding(Grammar::Typescript.id(), f))
        .collect();
    for file in shared {
        out.extend(
            file.report
                .iter()
                .flat_map(|r| &r.obligations)
                .filter(open)
                .map(|f| finding(&file.grammar, f)),
        );
        // A sink call that the shared route saw but could not bind. Its action is
        // not known, so it fits every sink entry with that name.
        out.extend(file.unmatched.iter().map(|u| Site {
            language: &file.grammar,
            name: &u.observation.callee,
            action: None,
        }));
    }
    out
}

/// Whether a site may come from this sink entry. Names are compared whole: the
/// engine records only the last name of a callee, so `subquery` never fits `query`.
/// A language entry fits only a call in a file of its language.
fn fits(
    sink: bool,
    syntax: Option<(Grammar, &str)>,
    named: Option<(&str, Option<&str>)>,
    site: &Site<'_>,
) -> bool {
    if !sink {
        return false;
    }
    match (syntax, named) {
        (Some((grammar, name)), _) => grammar.id() == site.language && name == site.name,
        (None, Some((last, action))) => {
            last == site.name
                && match (action, site.action) {
                    (Some(want), Some(got)) => want == got,
                    _ => true,
                }
        }
        (None, None) => false,
    }
}

pub(super) fn check(
    policy: &ProjectPolicy,
    observed_sinks: &BTreeSet<(String, String)>,
    syntax_guards: &[Observation],
    call_names: &BTreeSet<String>,
    analysis: Option<&Report>,
    shared: &[&SharedFile],
) -> Vec<UnmatchedPolicyEntry> {
    let entries = policy.entries();
    let mut credited = vec![false; entries.len()];
    let mut ambiguous = vec![false; entries.len()];
    // Syntax entries: only an observation of the inventory credits them.
    for (i, entry) in entries.iter().enumerate() {
        if let Some((grammar, name)) = entry.syntax() {
            let is = |language: &str, callee: &str| language == grammar.id() && callee == name;
            credited[i] = if entry.is_sink() {
                observed_sinks.iter().any(|(l, c)| is(l, c))
            } else {
                syntax_guards.iter().any(|o| is(o.language, &o.callee))
            };
        }
    }
    // Imported and SQL sinks: the entry that the engine matched a call to.
    let matched = matched(analysis, shared);
    for callee in matched.values() {
        for (i, entry) in entries.iter().enumerate() {
            credited[i] |= entry.is_sink() && entry.is_matched_by(callee);
        }
    }
    // Any other site credits an entry only when it fits no other.
    for site in sites(analysis, shared, &matched) {
        let fitting: Vec<usize> = (0..entries.len())
            .filter(|&i| {
                let e = &entries[i];
                fits(e.is_sink(), e.syntax(), e.named(), &site)
            })
            .collect();
        match fitting.as_slice() {
            [only] => {
                if entries[*only].named().is_some() {
                    credited[*only] = true;
                }
            }
            many => {
                for &i in many {
                    ambiguous[i] = true;
                }
            }
        }
    }
    let mut unmatched = Vec::new();
    for (i, entry) in entries.iter().enumerate() {
        if let (false, Some((last, _))) = (entry.is_sink(), entry.named()) {
            // An approximation by name. A guard is only listed, so it cannot hide an
            // obligation.
            credited[i] = call_names.contains(last);
        }
        if credited[i] {
            continue;
        }
        unmatched.push(UnmatchedPolicyEntry {
            kind: entry.kind(),
            index: entry.index() as u64,
            callee: entry.callee().to_owned(),
            reason: if ambiguous[i] { "ambiguous" } else { "no_site" },
        });
    }
    unmatched.sort();
    unmatched
}

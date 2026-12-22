//! Project rules describe observations. Only the independently validated
//! legacy projection is eligible for call classification.
use super::{
    CalleePattern, ExplicitSink, Guard, Policy, PolicyError,
    digest::CanonicalDocument,
    parse::{self, Document, Located, SinkRule},
    validate::{self, Key, canonical_order},
};
use veryn_core::{
    canon::{ToCanonical, ValueWriter, Written, to_pretty_document},
    id::{ContentDigest, RepoPath},
    report::PolicyCallee,
};
use veryn_lang::universal::{self, Call, Grammar};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyntaxCallee {
    pub grammar: Grammar,
    pub module: Option<String>,
    pub name: String,
}

impl ToCanonical for SyntaxCallee {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        out.object(|m| {
            m.field("tag", "syntax");
            m.field("lang", self.grammar.id());
            m.field("module", &self.module);
            m.field("name", &self.name);
        })
    }
}

pub type SyntaxGuard = Guard<SyntaxCallee>;
pub type SyntaxSink = ExplicitSink<SyntaxCallee>;
veryn_core::canonical_struct!(SyntaxGuard {
    callee,
    kind,
    establishes,
    arity,
    context
});
veryn_core::canonical_struct!(SyntaxSink {
    callee,
    action,
    resource,
    arity,
    context
});

pub(super) enum Callee {
    Legacy(CalleePattern),
    Syntax(SyntaxCallee),
}

/// Whether a policy entry is a `[[sink]]` or a `[[guard]]` table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum EntryKind {
    Sink,
    Guard,
}

impl EntryKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sink => "sink",
            Self::Guard => "guard",
        }
    }
}

/// How a run can tell that a policy entry matched a call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EntryTarget {
    /// A syntax entry. Only [`ProjectPolicy::observe`] credits it.
    /// `module` is the callee of an entry that names a module.
    Syntax {
        grammar: Grammar,
        name: String,
        module: Option<PolicyCallee>,
    },
    /// An imported or SQL entry. A call that the engine matched to it credits it by
    /// `callee`. A site without such a match can only fit by `last`, which is the method
    /// if there is one and the imported name otherwise. `action` is the action of an
    /// explicit sink; SQL sinks and guards have none.
    Named {
        callee: PolicyCallee,
        last: String,
        action: Option<String>,
    },
}

/// One `[[sink]]` or `[[guard]]` table of the policy file, in file order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PolicyEntry {
    pub kind: EntryKind,
    /// Zero-based position among the tables of the same kind.
    pub index: usize,
    /// The callee as written: `import.name` or `import.name.method`, or
    /// `lang:module.name` and `lang:name` for a syntax entry.
    pub callee: String,
    pub target: EntryTarget,
}

/// Read through methods, so the policy module's export list stays unchanged.
impl PolicyEntry {
    /// `sink` or `guard`.
    pub fn kind(&self) -> &'static str {
        self.kind.as_str()
    }
    pub fn is_sink(&self) -> bool {
        self.kind == EntryKind::Sink
    }
    pub fn index(&self) -> usize {
        self.index
    }
    pub fn callee(&self) -> &str {
        &self.callee
    }
    /// The grammar and name of a syntax entry.
    pub fn syntax(&self) -> Option<(Grammar, &str)> {
        match &self.target {
            EntryTarget::Syntax { grammar, name, .. } => Some((*grammar, name)),
            EntryTarget::Named { .. } => None,
        }
    }
    /// The last name and, for an explicit sink, the action of an imported or SQL entry.
    pub fn named(&self) -> Option<(&str, Option<&str>)> {
        match &self.target {
            EntryTarget::Named { last, action, .. } => Some((last, action.as_deref())),
            EntryTarget::Syntax { .. } => None,
        }
    }
    /// The module and export that this entry names for a file of this language. A
    /// syntax entry applies to its own language, and only if it has a module.
    pub fn export_for(&self, file: Grammar) -> Option<&PolicyCallee> {
        match &self.target {
            EntryTarget::Named { callee, .. } => Some(callee),
            EntryTarget::Syntax {
                grammar, module, ..
            } => module.as_ref().filter(|_| *grammar == file),
        }
    }
    /// Whether the engine matched a call to exactly this imported or SQL entry.
    pub fn is_matched_by(&self, matched: &PolicyCallee) -> bool {
        matches!(&self.target, EntryTarget::Named { callee, .. } if callee == matched)
    }
}

fn named(c: &CalleePattern, action: Option<&str>) -> EntryTarget {
    EntryTarget::Named {
        callee: PolicyCallee {
            import: c.import.clone(),
            name: c.name.clone(),
            method: c.method.clone(),
        },
        last: c.method.clone().unwrap_or_else(|| c.name.clone()),
        action: action.map(str::to_owned),
    }
}

fn entry(kind: EntryKind, index: usize, callee: &Callee, action: Option<&str>) -> PolicyEntry {
    let (callee, target) = match callee {
        Callee::Legacy(c) => (legacy_spelling(c), named(c, action)),
        Callee::Syntax(c) => (
            match &c.module {
                Some(module) => format!("{}:{module}.{}", c.grammar.id(), c.name),
                None => format!("{}:{}", c.grammar.id(), c.name),
            },
            EntryTarget::Syntax {
                grammar: c.grammar,
                name: c.name.clone(),
                module: c.module.as_ref().map(|import| PolicyCallee {
                    import: import.clone(),
                    name: c.name.clone(),
                    method: None,
                }),
            },
        ),
    };
    PolicyEntry {
        kind,
        index,
        callee,
        target,
    }
}

fn legacy_spelling(c: &CalleePattern) -> String {
    match &c.method {
        Some(method) => format!("{}.{}.{method}", c.import, c.name),
        None => format!("{}.{}", c.import, c.name),
    }
}

/// Every sink and guard table in file order, numbered per kind.
fn entries(doc: &Document<Callee>) -> Vec<PolicyEntry> {
    let guards = doc
        .guard
        .iter()
        .enumerate()
        .map(|(index, located)| entry(EntryKind::Guard, index, &located.rule.callee, None));
    let sinks = doc
        .sink
        .iter()
        .enumerate()
        .map(|(index, located)| match &located.rule {
            SinkRule::Sql(sql) => PolicyEntry {
                kind: EntryKind::Sink,
                index,
                callee: legacy_spelling(&sql.callee),
                target: named(&sql.callee, None),
            },
            SinkRule::Explicit(rule) => {
                entry(EntryKind::Sink, index, &rule.callee, Some(&rule.action))
            }
        });
    sinks.chain(guards).collect()
}

/// Check the spelling against an inert call in the selected grammar. Require
/// the entire supplied spelling to survive as a single static terminal.
/// No input is executed or resolved.
pub(super) fn terminal(grammar: Grammar, name: &str) -> bool {
    use Grammar::*;
    if name.trim().is_empty() || name.chars().any(char::is_control) {
        return false;
    }
    // Bash exposes glob patterns as plain words. Their runtime spelling
    // depends on expansion, even when the syntax tree has a single word.
    if grammar == Bash
        && (name.starts_with('~') || name.contains(['*', '?', '[', '$', '{', '\\', '`']))
    {
        return false;
    }
    let (prefix, suffix) = match grammar {
        Bash => ("", "\n"),
        C | Cpp | Dart => ("void f(){obj.", "();}"),
        Csharp | Java => ("class X {void f(){obj.", "();}}"),
        Go => ("package x\nfunc f(){obj.", "()}"),
        Kotlin => ("fun f(){obj.", "()}"),
        Php => ("<?php $obj->", "();"),
        Rust => ("fn f(){obj.", "();}"),
        Scala => ("object X {def f() = {obj.", "()}}"),
        Swift => ("func f(){obj.", "()}"),
        Elixir => ("Obj.", "()"),
        Javascript | Tsx | Typescript | Lua | Python | Ruby => ("obj.", "()"),
    };
    let Ok(path) = RepoPath::new("terminal") else {
        return false;
    };
    let source = format!("{prefix}{name}{suffix}");
    universal::index(grammar, &path, source.as_bytes()).is_ok_and(|index| {
        index.complete
            && matches!(index.calls.as_slice(), [call] if call.name.as_deref() == Some(name))
    })
}

#[derive(Clone, Debug)]
pub struct ProjectPolicy {
    legacy: Policy,
    guards: Vec<SyntaxGuard>,
    sinks: Vec<SyntaxSink>,
    version: ContentDigest,
    /// In file order, so not part of the canonical document, the version or `==`.
    entries: Vec<PolicyEntry>,
}

/// Two policies that differ only in the order of their tables are equal.
impl PartialEq for ProjectPolicy {
    fn eq(&self, other: &Self) -> bool {
        let Self {
            legacy,
            guards,
            sinks,
            version,
            entries: _,
        } = self;
        *legacy == other.legacy
            && *guards == other.guards
            && *sinks == other.sinks
            && *version == other.version
    }
}
impl Eq for ProjectPolicy {}

/// A name hit with unverified scope, never a resolved call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyntaxObservation<'a> {
    Guard(&'a SyntaxGuard),
    Sink(&'a SyntaxSink),
}

impl SyntaxObservation<'_> {
    pub fn scope_unverified(&self) -> bool {
        true
    }
}

impl ProjectPolicy {
    pub fn legacy(&self) -> &Policy {
        &self.legacy
    }
    pub fn syntax_guards(&self) -> &[SyntaxGuard] {
        &self.guards
    }
    pub fn syntax_sinks(&self) -> &[SyntaxSink] {
        &self.sinks
    }
    pub fn version(&self) -> &ContentDigest {
        &self.version
    }
    /// Every `[[sink]]` and `[[guard]]` table in file order, numbered per kind.
    pub fn entries(&self) -> &[PolicyEntry] {
        &self.entries
    }
    pub fn canonical_document(&self) -> String {
        to_pretty_document(self)
    }

    /// Qualifiers and module hints cannot establish or exclude a match.
    pub fn observe(&self, grammar: Grammar, call: &Call) -> Option<SyntaxObservation<'_>> {
        let name = call.name.as_deref()?;
        let hit = |c: &SyntaxCallee| c.grammar == grammar && c.name == name;
        self.guards
            .iter()
            .find(|r| hit(&r.callee))
            .map(SyntaxObservation::Guard)
            .or_else(|| {
                self.sinks
                    .iter()
                    .find(|r| hit(&r.callee))
                    .map(SyntaxObservation::Sink)
            })
    }
}

impl ToCanonical for ProjectPolicy {
    fn write_canonical(&self, out: ValueWriter<'_>) -> Written {
        let legacy = CanonicalDocument::of(&self.legacy);
        if self.guards.is_empty() && self.sinks.is_empty() {
            return legacy.write_canonical(out);
        }
        out.object(|m| {
            m.field("legacy", &legacy);
            m.field("syntax_guard", &self.guards);
            m.field("syntax_sink", &self.sinks);
        })
    }
}

/// Validate all declarations together, then validate the executable subset
/// again without syntax predicates. Keep the original paths for both checks.
pub fn parse_project(text: &str) -> Result<ProjectPolicy, PolicyError> {
    let doc = parse::project_document(text)?;
    validate::check(&doc, |c| match c {
        Callee::Legacy(pattern) => Key::Import(pattern.clone()),
        Callee::Syntax(c) => Key::Syntax(c.grammar, c.name.clone()),
    })?;
    let entries = entries(&doc);
    let mut legacy = Document {
        entrypoint: doc.entrypoint,
        implies: doc.implies,
        predicate: doc.predicate,
        loader: doc.loader,
        non_guard: doc.non_guard,
        guard: Vec::new(),
        sink: Vec::new(),
    };
    let mut guards = Vec::new();
    let mut sinks = Vec::new();
    for Located { at, rule } in doc.guard {
        let Guard {
            callee,
            kind,
            establishes,
            arity,
            context,
        } = rule;
        match callee {
            Callee::Legacy(callee) => legacy.guard.push(Located {
                at,
                rule: Guard {
                    callee,
                    kind,
                    establishes,
                    arity,
                    context,
                },
            }),
            Callee::Syntax(callee) => guards.push(Located {
                at,
                rule: Guard {
                    callee,
                    kind,
                    establishes,
                    arity,
                    context,
                },
            }),
        }
    }
    for Located { at, rule } in doc.sink {
        let rule = match rule {
            SinkRule::Sql(sql) => SinkRule::Sql(sql),
            SinkRule::Explicit(ExplicitSink {
                callee,
                action,
                resource,
                arity,
                context,
            }) => match callee {
                Callee::Legacy(callee) => SinkRule::Explicit(ExplicitSink {
                    callee,
                    action,
                    resource,
                    arity,
                    context,
                }),
                Callee::Syntax(callee) => {
                    sinks.push(Located {
                        at,
                        rule: ExplicitSink {
                            callee,
                            action,
                            resource,
                            arity,
                            context,
                        },
                    });
                    continue;
                }
            },
        };
        legacy.sink.push(Located { at, rule });
    }
    let legacy = validate::validate(legacy)?;
    let mut policy = ProjectPolicy {
        version: *legacy.version(),
        legacy,
        guards: canonical_order(guards),
        sinks: canonical_order(sinks),
        entries,
    };
    policy.version = ContentDigest::policy(&policy);
    Ok(policy)
}

/// The executable policy for one grammar on the shared route. Only neutral
/// rules for `grammar` that name a `module` bind, as the exact import pattern
/// `module` plus `name`; a rule without `module` stays observational and never
/// binds. No module is ever inferred from a spelling, a name or a path. SQL
/// sinks carry over unchanged with their tables and parameter keys. Legacy
/// guard, sink, loader and non-guard rules and every other grammar's rules are
/// left out. That a loader was declared is kept, because it rules out the owner proof.
/// The result is validated again on its own.
impl ProjectPolicy {
    /// See [`project_grammar`]. An associated function so the policy module's
    /// export list stays unchanged.
    pub fn project_grammar(text: &str, grammar: Grammar) -> Result<Policy, PolicyError> {
        project_grammar(text, grammar)
    }
}

fn project_grammar(text: &str, grammar: Grammar) -> Result<Policy, PolicyError> {
    let doc = parse::project_document(text)?;
    validate::check(&doc, |c| match c {
        Callee::Legacy(pattern) => Key::Import(pattern.clone()),
        Callee::Syntax(c) => Key::Syntax(c.grammar, c.name.clone()),
    })?;
    let qualified = |callee: Callee| match callee {
        Callee::Syntax(SyntaxCallee {
            grammar: g,
            module: Some(import),
            name,
        }) if g == grammar => Some(CalleePattern {
            import,
            name,
            method: None,
        }),
        _ => None,
    };
    let loader_declared = !doc.loader.is_empty();
    let row_tables = validate::row_tables(&doc.loader);
    let mut out = Document {
        entrypoint: doc.entrypoint,
        implies: doc.implies,
        predicate: doc.predicate,
        loader: Vec::new(),
        non_guard: Vec::new(),
        guard: Vec::new(),
        sink: Vec::new(),
    };
    for Located { at, rule } in doc.guard {
        let Guard {
            callee,
            kind,
            establishes,
            arity,
            context,
        } = rule;
        if let Some(callee) = qualified(callee) {
            out.guard.push(Located {
                at,
                rule: Guard {
                    callee,
                    kind,
                    establishes,
                    arity,
                    context,
                },
            });
        }
    }
    for Located { at, rule } in doc.sink {
        let rule = match rule {
            SinkRule::Sql(sql) => SinkRule::Sql(sql),
            SinkRule::Explicit(ExplicitSink {
                callee,
                action,
                resource,
                arity,
                context,
            }) => match qualified(callee) {
                Some(callee) => SinkRule::Explicit(ExplicitSink {
                    callee,
                    action,
                    resource,
                    arity,
                    context,
                }),
                None => continue,
            },
        };
        out.sink.push(Located { at, rule });
    }
    let mut policy = validate::validate(out)?;
    policy.loader_declared = loader_declared;
    policy.row_tables = row_tables;
    Ok(policy)
}

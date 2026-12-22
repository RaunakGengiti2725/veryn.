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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectPolicy {
    legacy: Policy,
    guards: Vec<SyntaxGuard>,
    sinks: Vec<SyntaxSink>,
    version: ContentDigest,
}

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

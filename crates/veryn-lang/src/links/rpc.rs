//! Source-level RPC and topic link observations. These observations do not imply reachability.
mod extract;
mod typed;

use super::Coverage;
use crate::universal::{self, Grammar, SourceKind};
use std::collections::{BTreeMap, BTreeSet};
use veryn_core::{canonical_struct, id::RepoPath};

#[derive(Debug, PartialEq, Eq)]
pub struct RpcServer {
    pub service: String,
    pub method: String,
    pub at: String,
    pub status: &'static str,
    pub cause: &'static str,
}
canonical_struct!(RpcServer {
    service,
    method,
    at,
    status,
    cause
});

#[derive(Debug, PartialEq, Eq)]
pub struct RpcClient {
    pub service: String,
    pub method: String,
    pub at: String,
    pub status: &'static str,
    pub cause: &'static str,
}
canonical_struct!(RpcClient {
    service,
    method,
    at,
    status,
    cause
});

#[derive(Debug, PartialEq, Eq)]
pub struct Producer {
    pub topic: String,
    pub at: String,
    pub status: &'static str,
    pub cause: &'static str,
}
canonical_struct!(Producer {
    topic,
    at,
    status,
    cause
});

#[derive(Debug, PartialEq, Eq)]
pub struct Consumer {
    pub topic: String,
    pub at: String,
    pub status: &'static str,
    pub cause: &'static str,
}
canonical_struct!(Consumer {
    topic,
    at,
    status,
    cause
});

#[derive(Debug, PartialEq, Eq)]
pub struct Link {
    pub kind: &'static str,
    pub from: String,
    pub to: String,
    pub key: String,
    pub status: &'static str,
}
canonical_struct!(Link {
    kind,
    from,
    to,
    key,
    status
});

#[derive(Debug, PartialEq, Eq)]
pub struct Unmatched {
    pub kind: &'static str,
    pub from: String,
}
canonical_struct!(Unmatched { kind, from });

#[derive(Debug, PartialEq, Eq)]
pub struct Report {
    pub schema: &'static str,
    pub rpc_server: Vec<RpcServer>,
    pub rpc_client: Vec<RpcClient>,
    pub producer: Vec<Producer>,
    pub consumer: Vec<Consumer>,
    pub link: Vec<Link>,
    pub unmatched: Vec<Unmatched>,
    pub coverage: Coverage,
}
canonical_struct!(Report {
    schema,
    rpc_server,
    rpc_client,
    producer,
    consumer,
    link,
    unmatched,
    coverage
});

#[derive(Debug)]
pub(super) struct ServerCandidate {
    pub class_or_type: String,
    pub service: String,
    pub method: String,
    pub at: String,
    pub registered_in_file: bool,
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Registration {
    pub class_or_type: String,
    pub service: Option<String>,
}

#[derive(Debug, Default)]
pub(super) struct FileFindings {
    pub server_candidates: Vec<ServerCandidate>,
    pub registrations: Vec<Registration>,
    pub rpc_client: Vec<RpcClient>,
    pub producer: Vec<Producer>,
    pub consumer: Vec<Consumer>,
}

fn is_supported(grammar: Grammar) -> bool {
    matches!(
        grammar,
        Grammar::Typescript
            | Grammar::Tsx
            | Grammar::Javascript
            | Grammar::Python
            | Grammar::Go
            | Grammar::Java
            | Grammar::Csharp
            | Grammar::Php
            | Grammar::Ruby
    )
}

/// Match across all supplied files, not just within the file or language of a call.
pub fn scan(files: &[(&RepoPath, &[u8])]) -> Report {
    let mut coverage = Coverage::default();
    let mut inputs = Vec::new();
    for &(path, bytes) in files {
        if let SourceKind::Grammar(g) = universal::classify(path) {
            if is_supported(g) {
                inputs.push((g, path, bytes));
            } else {
                *coverage.not_scanned.entry(g.id().into()).or_default() += 1;
            }
        }
    }
    let sources: BTreeMap<_, _> = files.iter().copied().collect();
    let observations = universal::with_index(&inputs, |index, root| {
        let path = index.module.repo_path();
        let bytes = sources.get(path)?;
        if root.has_error() {
            return None;
        }
        let src = std::str::from_utf8(bytes).ok()?;
        Some(collect(root, path.as_str(), src, index.grammar))
    });

    let mut report = Report {
        schema: "veryn.links-rpc/0",
        rpc_server: Vec::new(),
        rpc_client: Vec::new(),
        producer: Vec::new(),
        consumer: Vec::new(),
        link: Vec::new(),
        unmatched: Vec::new(),
        coverage,
    };

    let mut candidates_by_grammar: BTreeMap<Grammar, Vec<ServerCandidate>> = BTreeMap::new();
    let mut registrations_by_grammar: BTreeMap<Grammar, BTreeSet<Registration>> = BTreeMap::new();

    for ((grammar, _, _), result) in inputs.into_iter().zip(observations) {
        if let Ok(Some(findings)) = result {
            candidates_by_grammar
                .entry(grammar)
                .or_default()
                .extend(findings.server_candidates);
            registrations_by_grammar
                .entry(grammar)
                .or_default()
                .extend(findings.registrations);
            report.rpc_client.extend(findings.rpc_client);
            report.producer.extend(findings.producer);
            report.consumer.extend(findings.consumer);
            *report
                .coverage
                .scanned
                .entry(grammar.id().into())
                .or_default() += 1;
        } else {
            *report
                .coverage
                .not_scanned
                .entry(grammar.id().into())
                .or_default() += 1;
        }
    }

    for (grammar, candidates) in candidates_by_grammar {
        let regs = registrations_by_grammar.get(&grammar);
        for cand in candidates {
            let registered = cand.registered_in_file
                || regs.is_some_and(|set| {
                    set.iter().any(|r| {
                        r.class_or_type == cand.class_or_type
                            && (r.service.is_none()
                                || r.service.as_deref() == Some(cand.service.as_str()))
                    })
                });
            let (status, cause) = if registered {
                ("static", "")
            } else {
                ("unknown", "UnresolvedRegistration")
            };
            report.rpc_server.push(RpcServer {
                service: cand.service,
                method: cand.method,
                at: cand.at,
                status,
                cause,
            });
        }
    }

    report.match_and_sort();
    report
}

fn collect(root: tree_sitter::Node<'_>, file: &str, src: &str, grammar: Grammar) -> FileFindings {
    match grammar {
        Grammar::Typescript | Grammar::Tsx | Grammar::Javascript => {
            extract::collect_js(root, file, src)
        }
        Grammar::Python => extract::collect_python(root, file, src),
        Grammar::Ruby => extract::collect_ruby(root, file, src),
        Grammar::Go => typed::collect_go(root, file, src),
        Grammar::Java => typed::collect_java(root, file, src),
        Grammar::Csharp => typed::collect_csharp(root, file, src),
        Grammar::Php => typed::collect_php(root, file, src),
        _ => FileFindings::default(),
    }
}

pub(super) fn coordinate(at: &str) -> Option<(&str, usize, usize)> {
    let (prefix, column) = at.rsplit_once(':')?;
    let (file, line) = prefix.rsplit_once(':')?;
    Some((file, line.parse().ok()?, column.parse().ok()?))
}

impl Report {
    fn match_and_sort(&mut self) {
        self.rpc_server
            .sort_by(|a, b| coordinate(&a.at).cmp(&coordinate(&b.at)));
        self.rpc_client
            .sort_by(|a, b| coordinate(&a.at).cmp(&coordinate(&b.at)));
        self.producer
            .sort_by(|a, b| coordinate(&a.at).cmp(&coordinate(&b.at)));
        self.consumer
            .sort_by(|a, b| coordinate(&a.at).cmp(&coordinate(&b.at)));

        let mut servers: BTreeMap<(&str, &str), Vec<&RpcServer>> = BTreeMap::new();
        for s in self.rpc_server.iter().filter(|s| s.status == "static") {
            servers
                .entry((s.service.as_str(), s.method.as_str()))
                .or_default()
                .push(s);
        }
        for c in self.rpc_client.iter().filter(|c| c.status == "static") {
            let start = self.link.len();
            if let Some(cands) = servers.get(&(c.service.as_str(), c.method.as_str())) {
                let key = format!("{}/{}", c.service, c.method);
                for s in cands {
                    self.link.push(Link {
                        kind: "rpc",
                        from: c.at.clone(),
                        to: s.at.clone(),
                        key: key.clone(),
                        status: "linked",
                    });
                }
            }
            if start == self.link.len() {
                self.unmatched.push(Unmatched {
                    kind: "rpc",
                    from: c.at.clone(),
                });
            } else if self.link.len() > start + 1 {
                for link in &mut self.link[start..] {
                    link.status = "ambiguous";
                }
            }
        }

        let mut consumers: BTreeMap<&str, Vec<&Consumer>> = BTreeMap::new();
        for c in self.consumer.iter().filter(|c| c.status == "static") {
            consumers.entry(c.topic.as_str()).or_default().push(c);
        }
        for p in self.producer.iter().filter(|p| p.status == "static") {
            let start = self.link.len();
            if let Some(cands) = consumers.get(p.topic.as_str()) {
                for c in cands {
                    self.link.push(Link {
                        kind: "topic",
                        from: p.at.clone(),
                        to: c.at.clone(),
                        key: p.topic.clone(),
                        status: "linked",
                    });
                }
            }
            if start == self.link.len() {
                self.unmatched.push(Unmatched {
                    kind: "topic",
                    from: p.at.clone(),
                });
            }
        }

        self.link.sort_by(|a, b| {
            coordinate(&a.from)
                .cmp(&coordinate(&b.from))
                .then_with(|| coordinate(&a.to).cmp(&coordinate(&b.to)))
        });
        self.unmatched
            .sort_by(|a, b| coordinate(&a.from).cmp(&coordinate(&b.from)));
    }
}

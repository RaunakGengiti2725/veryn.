use super::report;
use std::{collections::BTreeSet, process::Output};
use veryn_core::id::{ContentDigest, RepoPath};

#[derive(Debug, PartialEq, Eq)]
pub enum Reason {
    UnsupportedEvent,
    InvalidPath,
    MissingIdentity,
    Stale,
    Exit(Option<i32>),
    Schema,
    Malformed,
    Incomplete,
    Skipped,
    Unlisted,
    InsufficientCoverage,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Silent,
    Brief(Vec<u8>),
    Unavailable(Reason),
}

enum Kind {
    BeforeEdit,
    AfterEdit,
}

pub struct Event {
    session: String,
    kind: Kind,
    path: RepoPath,
    snapshot: ContentDigest,
}

impl Event {
    pub fn new(session: &str, kind: &str, path: &str, snapshot: &str) -> Result<Self, Reason> {
        if session.trim().is_empty() {
            return Err(Reason::MissingIdentity);
        }
        Ok(Self {
            session: session.to_owned(),
            kind: match kind {
                "before_edit" => Kind::BeforeEdit,
                "after_edit" => Kind::AfterEdit,
                _ => return Err(Reason::UnsupportedEvent),
            },
            path: RepoPath::new(path).map_err(|_| Reason::InvalidPath)?,
            snapshot: snapshot.parse().map_err(|_| Reason::MissingIdentity)?,
        })
    }
}

#[derive(Default)]
pub struct Simulator {
    sent: BTreeSet<(String, ContentDigest, RepoPath)>,
}

impl Simulator {
    pub fn respond(&mut self, event: Result<Event, Reason>, output: &Output) -> Outcome {
        let event = match event {
            Ok(event) => event,
            Err(reason) => return Outcome::Unavailable(reason),
        };
        if !output.status.success() {
            return Outcome::Unavailable(Reason::Exit(output.status.code()));
        }
        // Validate before deduplication: even a repeat can carry stale data.
        match report::brief(&output.stdout, event.snapshot, &event.path) {
            Err(reason) => Outcome::Unavailable(reason),
            Ok(Some(bytes))
                if matches!(event.kind, Kind::BeforeEdit)
                    && self
                        .sent
                        .insert((event.session, event.snapshot, event.path)) =>
            {
                Outcome::Brief(bytes)
            }
            Ok(_) => Outcome::Silent,
        }
    }
}

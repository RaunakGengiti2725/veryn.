use super::{project, report};
use std::{collections::BTreeSet, process::Output};
use veryn_core::id::{ContentDigest, RepoPath};
use veryn_core::report::project::ProjectReport;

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
    project_sent: BTreeSet<(String, ContentDigest, RepoPath)>,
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
        let brief = report::brief(&output.stdout, event.snapshot, &event.path);
        Self::deliver(&mut self.sent, event, brief)
    }

    pub fn respond_project(
        &mut self,
        event: Result<Event, Reason>,
        report: &ProjectReport,
    ) -> Outcome {
        let event = match event {
            Ok(event) => event,
            Err(reason) => return Outcome::Unavailable(reason),
        };
        if event.snapshot != report.inputs().project_digest {
            return Outcome::Unavailable(Reason::Stale);
        }
        let brief = project::brief(report, &event.path);
        Self::deliver(&mut self.project_sent, event, brief)
    }

    // Validate before deduplication: even a repeat can carry stale data.
    fn deliver(
        sent: &mut BTreeSet<(String, ContentDigest, RepoPath)>,
        event: Event,
        brief: Result<Option<Vec<u8>>, Reason>,
    ) -> Outcome {
        match brief {
            Err(reason) => Outcome::Unavailable(reason),
            Ok(Some(bytes))
                if matches!(event.kind, Kind::BeforeEdit)
                    && sent.insert((event.session, event.snapshot, event.path)) =>
            {
                Outcome::Brief(bytes)
            }
            Ok(_) => Outcome::Silent,
        }
    }
}

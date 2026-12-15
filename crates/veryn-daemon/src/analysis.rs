//! One cold analysis, exactly as `veryn analyze` runs it for the JSON formats.
//!
//! This mirrors the CLI's `analyze` function step for step: the same capture entry
//! point and classifier, the same default worker count, and the same choice between the
//! legacy single-language document and the project report. The parity tests hold the
//! two together; a change to the CLI's selection logic must be repeated here.

use std::{io, sync::Arc, thread};

use veryn_core::{
    canon::{to_compact_document, to_pretty_document},
    id::{RepoPath, RepoPathError},
};
use veryn_store::capture::{self, CaptureError, ProjectOptions};
use veryn_verify::cold;

use crate::protocol::{Analyze, ErrorKind, Format};

/// Why a request produced no document.
#[derive(Debug, thiserror::Error)]
pub enum AnalyzeError {
    /// The daemon's working directory is unrelated to the client's, so a relative root
    /// has no meaning here. The client's `request` resolves it before sending.
    #[error("root must be an absolute path")]
    RelativeRoot,
    /// The CLI rejects the same counts while parsing its arguments.
    #[error("invalid worker count {0}")]
    Threads(usize),
    #[error(transparent)]
    PolicyPath(#[from] RepoPathError),
    #[error(transparent)]
    Capture(#[from] CaptureError),
    #[error(transparent)]
    Parallelism(io::Error),
    #[error(transparent)]
    Cold(#[from] cold::Error),
}

impl AnalyzeError {
    /// The CLI exit code this failure corresponds to: what the CLI refuses while
    /// parsing arguments is `Usage`, everything else is `Runtime`.
    pub fn kind(&self) -> ErrorKind {
        match self {
            Self::RelativeRoot | Self::Threads(_) => ErrorKind::Usage,
            Self::PolicyPath(_) | Self::Capture(_) | Self::Parallelism(_) | Self::Cold(_) => {
                ErrorKind::Runtime
            }
        }
    }
}

/// The analysis worker count. The CLI's `--threads` check is applied as it is, then
/// the count is capped at the machine's parallelism: the document is the same for any
/// width, and a client must not start thousands of threads in a resident process.
fn width(threads: Option<usize>) -> Result<usize, AnalyzeError> {
    let available = thread::available_parallelism()
        .map_err(AnalyzeError::Parallelism)?
        .get();
    match threads {
        Some(n) if cold::Driver::supports_threads(n) => Ok(n.min(available)),
        Some(n) => Err(AnalyzeError::Threads(n)),
        None => Ok(available),
    }
}

/// Captures `request.root` afresh and returns the document the CLI would print.
pub fn document(request: &Analyze) -> Result<String, AnalyzeError> {
    if !request.root.is_absolute() {
        return Err(AnalyzeError::RelativeRoot);
    }
    let threads = width(request.threads)?;
    let snapshot = capture::project(
        &request.root,
        &RepoPath::new("policy.toml")?,
        &ProjectOptions::new(Arc::new(cold::classify_project_path)),
    )?;
    let report =
        cold::Driver::new(threads)?.analyze_project_observed(&snapshot, None, |_, _| {})?;
    let pretty = request.format == Format::JsonPretty;
    Ok(
        if !request.coverage
            && report.legacy_output_eligible()
            && let Some(inner) = report.analysis()
        {
            if pretty {
                to_pretty_document(inner)
            } else {
                to_compact_document(inner)
            }
        } else if pretty {
            to_pretty_document(&report)
        } else {
            to_compact_document(&report)
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_width_is_the_requested_one_capped_at_the_machine() {
        let available = thread::available_parallelism().unwrap().get();
        assert_eq!(width(None).unwrap(), available);
        assert_eq!(width(Some(1)).unwrap(), 1);
        assert_eq!(width(Some(available + 1)).unwrap(), available);
        assert_eq!(width(Some(65_535)).unwrap(), available);
        assert!(matches!(width(Some(0)), Err(AnalyzeError::Threads(0))));
    }
}

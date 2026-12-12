//! Offline, single-directory analysis. Only a complete report goes to stdout.

mod summary;

use std::{
    env,
    ffi::OsStr,
    io::{self, Write},
    path::Path,
    process::ExitCode,
};
use veryn_core::{
    canon::{to_compact_document, to_pretty_document},
    id::RepoPath,
    snapshot::Language,
};
use veryn_store::capture::{self, CaptureOptions};
use veryn_verify::cold;

enum Format {
    Json { pretty: bool },
    Summary,
}

fn analyze(root: &Path, format: Format) -> Result<(), Box<dyn std::error::Error>> {
    let options =
        CaptureOptions::with_analyzed(cold::EXTENSIONS.map(|ext| (ext, Language::TypeScript)));
    let snapshot = capture::from_dir(root, &RepoPath::new("policy.toml")?, &options)?;
    let report = cold::analyze(&snapshot)?;
    let document = match format {
        Format::Json { pretty: true } => to_pretty_document(&report),
        Format::Json { pretty: false } => to_compact_document(&report),
        Format::Summary => summary::render(&report),
    };
    let mut stdout = io::stdout().lock();
    stdout.write_all(document.as_bytes())?;
    stdout.flush()?;
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let usage = || {
        eprintln!("usage: veryn analyze <dir> --format <json|summary> [--pretty]");
        ExitCode::from(64)
    };
    let [command, root, flag, format, options @ ..] = args.as_slice() else {
        return usage();
    };
    if command != "analyze"
        || root.is_empty()
        || root.as_encoded_bytes().starts_with(b"-")
        || flag != "--format"
        || !(options.is_empty() || options == [OsStr::new("--pretty")])
    {
        return usage();
    }
    let format = match format.to_str() {
        Some("json") => Format::Json {
            pretty: !options.is_empty(),
        },
        Some("summary") => Format::Summary,
        _ => return usage(),
    };
    match analyze(Path::new(root), format) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("veryn: {error}");
            ExitCode::FAILURE
        }
    }
}

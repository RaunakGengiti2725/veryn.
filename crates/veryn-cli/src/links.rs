use std::{
    ffi::OsString,
    io::{self, Write},
    path::Path,
    process::ExitCode,
    sync::Arc,
};
use veryn_core::{
    canon::to_compact_document,
    id::RepoPath,
    snapshot::{GrammarId, Route, SourceRoute},
};
use veryn_lang::{
    links,
    universal::{SourceKind, classify},
};
use veryn_store::capture::{self, ProjectOptions};

pub const USAGE: &str = "usage: veryn links <dir>";

pub fn main(args: &[OsString]) -> ExitCode {
    let root = match args {
        [path] if !path.is_empty() && !path.as_encoded_bytes().starts_with(b"-") => Path::new(path),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(64);
        }
    };
    match write_report(root) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("veryn: {err}");
            ExitCode::FAILURE
        }
    }
}

fn write_report(root: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let options = ProjectOptions::new(Arc::new(|path| match classify(path) {
        SourceKind::Grammar(g) => Some(SourceRoute::Grammar(GrammarId::new(g.id()).ok()?)),
        SourceKind::Declaration => Some(SourceRoute::Declaration),
        SourceKind::Unsupported(_) => None,
    }));
    let snapshot = capture::project(root, &RepoPath::new("policy.toml")?, &options)?;
    let mut files = Vec::new();
    let mut skipped = Vec::new();
    for (name, entry) in snapshot.entries() {
        if let Some(file) = entry.source() {
            files.push((
                RepoPath::from_bytes(&name.to_bytes())?,
                file.bytes().as_ref(),
            ));
        } else {
            match entry.route() {
                Some(Route::Grammar(g)) => skipped.push(g.as_str().to_owned()),
                Some(Route::UnsupportedLanguage(lang)) => skipped.push(lang.as_str().to_owned()),
                Some(Route::Declaration) => skipped.push("typescript".into()),
                _ => {}
            }
        }
    }
    let inputs: Vec<_> = files.iter().map(|(path, bytes)| (path, *bytes)).collect();
    let mut report = links::scan(&inputs);
    for lang in skipped {
        *report.coverage.not_scanned.entry(lang).or_default() += 1;
    }
    io::stdout()
        .lock()
        .write_all(to_compact_document(&report).as_bytes())?;
    Ok(())
}

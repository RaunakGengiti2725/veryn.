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

pub const USAGE: &str = "usage: veryn links [--rpc] <dir>";

pub fn main(args: &[OsString]) -> ExitCode {
    let (rpc, rest) = match args {
        [flag, rest @ ..] if flag == "--rpc" => (true, rest),
        _ => (false, args),
    };
    let [path] = rest else {
        eprintln!("{USAGE}");
        return ExitCode::from(64);
    };
    if path.is_empty() || path.as_encoded_bytes().starts_with(b"-") {
        eprintln!("{USAGE}");
        return ExitCode::from(64);
    }
    match write_report(Path::new(path), rpc) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            crate::summary::print_error(err);
            ExitCode::FAILURE
        }
    }
}

fn write_report(root: &Path, rpc: bool) -> Result<(), Box<dyn std::error::Error>> {
    let options = ProjectOptions::new(Arc::new(|path| match classify(path) {
        SourceKind::Grammar(g) => Some(SourceRoute::Grammar(GrammarId::new(g.id()).ok()?)),
        SourceKind::Declaration => Some(SourceRoute::Declaration),
        SourceKind::Unsupported(_) => None,
    }));
    let snapshot = capture::project(root, &RepoPath::new("policy.toml")?, &options)
        .map_err(|e| crate::capture_error(e, root, Path::new("policy.toml")))?;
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
    let add_skipped = |coverage: &mut links::Coverage| {
        for lang in skipped {
            *coverage.not_scanned.entry(lang).or_default() += 1;
        }
    };
    let document = if rpc {
        let mut report = links::rpc::scan(&inputs);
        add_skipped(&mut report.coverage);
        to_compact_document(&report)
    } else {
        let mut report = links::scan(&inputs);
        add_skipped(&mut report.coverage);
        to_compact_document(&report)
    };
    io::stdout().lock().write_all(document.as_bytes())?;
    Ok(())
}

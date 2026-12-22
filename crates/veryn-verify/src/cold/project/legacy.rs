//! Reconstruct the strict capture inventory from the same immutable bytes.
use super::*;
use veryn_core::snapshot::{
    FileEntry, Language, ProjectSkipReason as Skip, Route, SkipReason, Snapshot,
};

/// Suffixes not in the grammar registry that remain listed as `UnsupportedLanguage`.
/// A project containing any file that selects a registered grammar outside the
/// TypeScript route (or any suffix below) is not eligible for `veryn.analysis/0`
/// output, so legacy `analysis/0` bytes cannot change.
const EXTRA_RECOGNIZED: [&str; 4] = ["sql", "vue", "svelte", "astro"];

fn is_registry_grammar_name(name: &[u8]) -> bool {
    if let Ok(repo) = RepoPath::from_bytes(name) {
        return matches!(classify(&repo), SourceKind::Grammar(_));
    }
    name.iter()
        .rposition(|&b| b == b'.')
        .filter(|&i| i > 0)
        .and_then(|i| std::str::from_utf8(&name[i + 1..]).ok())
        .and_then(|ext| RepoPath::new(&format!("x.{ext}")).ok())
        .is_some_and(|probe| matches!(classify(&probe), SourceKind::Grammar(_)))
}

/// What follows the last `.` of the file name, unless that `.` starts the name. Deep
/// analysis compares it with `cold::EXTENSIONS` exactly, the registry folds its case.
pub(super) fn extension(path: &[u8]) -> &str {
    let name = path.rsplit(|&b| b == b'/').next().unwrap_or_default();
    name.iter()
        .rposition(|&b| b == b'.')
        .filter(|&i| i > 0)
        .and_then(|i| std::str::from_utf8(&name[i + 1..]).ok())
        .unwrap_or_default()
}

// The registry folds the declaration suffix but strict capture is case-sensitive.
pub(super) fn unavailable(name: &str) -> bool {
    [".D.ts", ".D.mts", ".D.cts"]
        .iter()
        .any(|suffix| name.ends_with(suffix))
}

pub(super) fn project(
    s: &ProjectSnapshot,
    policy: &ProjectPolicy,
) -> Result<Option<(Snapshot, bool)>, Error> {
    let syntax = !policy.syntax_guards().is_empty() || !policy.syntax_sinks().is_empty();
    let p = policy.legacy();
    // Validation installs the built-in predicates even for an empty projection.
    // A schema-only legacy policy still requests strict analysis.
    if syntax
        && p.entrypoints().is_empty()
        && p.guards().is_empty()
        && p.sinks().is_empty()
        && p.explicit_sinks().is_empty()
        && p.non_guards().is_empty()
        && p.loaders().is_empty()
        && p.predicates().values().all(|info| {
            info.context.is_empty() && info.invalidated_by == policy::Trigger::default_set()
        })
        && p.implications().is_empty()
    {
        return Ok(None);
    }
    let mut eligible = !syntax;
    let mut files = BTreeMap::new();
    let mut skipped = BTreeMap::new();
    for (path, entry) in s.entries() {
        if entry.non_source().is_some() {
            continue;
        }
        let raw = path.to_bytes();
        let name = raw.rsplit(|&b| b == b'/').next().unwrap_or_default();
        let declaration = [".d.ts", ".d.mts", ".d.cts"]
            .iter()
            .any(|d| name.ends_with(d.as_bytes()));
        let ext = extension(name);
        let ts = super::super::EXTENSIONS.contains(&ext);
        if unavailable(path.as_str()) {
            eligible = false;
            if matches!(entry, ProjectEntry::NotOpened(_)) {
                continue;
            }
        }
        eligible &= (declaration || ts) && !matches!(entry, ProjectEntry::InvalidPath(_));
        let grammar_route = matches!(entry.route(), Some(Route::Grammar(_)))
            || (entry.route().is_none() && is_registry_grammar_name(name));
        let recognized = grammar_route || EXTRA_RECOGNIZED.contains(&ext);
        let skip = match entry.skip_reason() {
            Some(Skip::Symlink) => SkipReason::Symlink,
            _ if !declaration && !recognized => continue,
            Some(Skip::NonUtf8Path) => SkipReason::NonUtf8Path,
            Some(Skip::UnportablePath) => SkipReason::UnportablePath,
            _ if declaration => SkipReason::DeclarationFile,
            _ if !ts => SkipReason::UnsupportedLanguage,
            Some(Skip::TooLarge) => SkipReason::TooLarge,
            Some(Skip::ReadError(kind)) => SkipReason::ReadError(kind),
            _ => {
                if let Some(text) = entry.source().and_then(|f| f.text()) {
                    files.insert(
                        RepoPath::from_bytes(&raw)
                            .map_err(|_| Error::InvalidRoute(path.clone()))?,
                        FileEntry::new(text, Language::TypeScript),
                    );
                    continue;
                }
                SkipReason::NonUtf8
            }
        };
        skipped.insert(path.clone(), skip);
    }
    Ok(s.policy().map(|source| {
        (
            Snapshot::new(files, skipped, s.excluded_dirs().clone(), source.clone()),
            eligible,
        )
    }))
}

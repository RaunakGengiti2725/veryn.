//! Deterministic module path lookup in one immutable snapshot.
//!
//! A resolved path is not evidence that the module exports a requested name.
//! Keep the ordered misses even on success: adding an earlier candidate can
//! change the winner without changing the selected file.

pub mod calls;
pub mod classified;
mod configured;
pub mod graph;
pub mod require;
pub mod require_members;
pub mod settings;
pub use settings::ResolutionSettings;
pub mod worker;

pub use configured::ConfiguredEdges;

use std::collections::{BTreeMap, BTreeSet};
use veryn_core::{
    id::RepoPath,
    snapshot::{Language, SkipReason, Snapshot},
};

const EXTENSIONS: [&str; 6] = [".ts", ".tsx", ".js", ".mjs", ".cjs", ".jsx"];

/// The caller distinguishes literals from dynamic expressions and requests
/// that depend on configuration such as TypeScript path mappings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request<'a> {
    Script(&'a str),
    Python(&'a str),
    Dynamic,
    Configured,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolution {
    pub target: Result<RepoPath, Failure>,
    /// Absent paths in probe order, up to the winner or first blocker.
    pub missing: Vec<RepoPath>,
    /// Regular package initializers traversed before a Python target.
    pub packages: Vec<RepoPath>,
}

/// Only `Missing` means a supported search exhausted its candidates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    Missing,
    MissingImporter,
    EscapesRoot,
    Skipped(RepoPath, SkipReason),
    Excluded(RepoPath),
    WrongLanguage(RepoPath),
    NotPackage(RepoPath),
    NamespacePackage(RepoPath),
    Declaration,
    BareSpecifier,
    InvalidSpecifier,
    Dynamic,
    Configuration,
}

#[derive(Clone, Copy)]
enum Block {
    Skipped(SkipReason),
    Excluded,
}

/// Reuse the snapshot's file index. Borrow directory and blocker names, so
/// none of these lookups depends on host path or case conventions.
pub struct Resolver<'a> {
    snapshot: &'a Snapshot,
    directories: BTreeSet<&'a str>,
    blocked: BTreeMap<&'a str, Block>,
}

impl<'a> Resolver<'a> {
    pub fn new(snapshot: &'a Snapshot) -> Self {
        let mut blocked = BTreeMap::new();
        for (path, reason) in snapshot.skipped() {
            blocked.insert(path.as_str(), Block::Skipped(*reason));
        }
        for path in snapshot.excluded_dirs() {
            blocked.insert(path.as_str(), Block::Excluded);
        }
        let mut directories = BTreeSet::new();
        for mut name in snapshot
            .files()
            .keys()
            .map(RepoPath::as_str)
            .chain(blocked.keys().copied())
        {
            while let Some((parent, _)) = name.rsplit_once('/') {
                if !directories.insert(parent) {
                    break;
                }
                name = parent;
            }
        }
        Self {
            snapshot,
            directories,
            blocked,
        }
    }

    pub fn resolve(&self, importer: &RepoPath, request: Request<'_>) -> Resolution {
        let mut search = Search {
            resolver: self,
            missing: vec![],
            packages: vec![],
        };
        let target = search.run(importer, request);
        Resolution {
            target,
            missing: search.missing,
            packages: search.packages,
        }
    }

    // CapturedPath preserves valid RepoPath text verbatim. Comparing whole
    // prefixes avoids both lossy byte decoding and sibling prefix collisions.
    fn check_access(&self, path: &RepoPath) -> Result<(), Failure> {
        if self.blocked.is_empty() {
            return Ok(());
        }
        let text = path.as_str();
        for end in text.match_indices('/').map(|(i, _)| i).chain([text.len()]) {
            let prefix = &text[..end];
            if let Some(block) = self.blocked.get(prefix) {
                let name = repo_path(prefix)?;
                return Err(match block {
                    Block::Skipped(reason) => Failure::Skipped(name, *reason),
                    Block::Excluded => Failure::Excluded(name),
                });
            }
        }
        Ok(())
    }
}

fn repo_path(name: &str) -> Result<RepoPath, Failure> {
    RepoPath::new(name).map_err(|_| Failure::InvalidSpecifier)
}

fn child(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_owned()
    } else {
        format!("{dir}/{name}")
    }
}

fn declaration(name: &str) -> bool {
    [".d.ts", ".d.mts", ".d.cts"]
        .iter()
        .any(|suffix| name.ends_with(suffix))
}

struct Search<'r, 's> {
    resolver: &'r Resolver<'s>,
    missing: Vec<RepoPath>,
    packages: Vec<RepoPath>,
}

impl Search<'_, '_> {
    fn run(&mut self, importer: &RepoPath, request: Request<'_>) -> Result<RepoPath, Failure> {
        self.resolver.check_access(importer)?;
        let entry = self
            .resolver
            .snapshot
            .files()
            .get(importer)
            .ok_or(Failure::MissingImporter)?;
        let dir = importer
            .as_str()
            .rsplit_once('/')
            .map_or("", |(dir, _)| dir);
        match request {
            Request::Dynamic => Err(Failure::Dynamic),
            Request::Configured => Err(Failure::Configuration),
            Request::Script(spec) if entry.language() != Language::Python => {
                if declaration(importer.as_str()) {
                    return Err(Failure::Declaration);
                }
                self.script(dir, spec)
            }
            Request::Python(name) if entry.language() == Language::Python => self.python(dir, name),
            _ => Err(Failure::WrongLanguage(importer.clone())),
        }
    }

    fn probe(&mut self, name: &str) -> Result<Option<RepoPath>, Failure> {
        let path = repo_path(name)?;
        self.resolver.check_access(&path)?;
        let Some(entry) = self.resolver.snapshot.files().get(&path) else {
            self.missing.push(path);
            return Ok(None);
        };
        if (entry.language() == Language::Python) != name.ends_with(".py") {
            return Err(Failure::WrongLanguage(path));
        }
        Ok(Some(path))
    }

    fn extensions(&mut self, stem: &str) -> Result<Option<RepoPath>, Failure> {
        for ext in EXTENSIONS {
            let candidate = format!("{stem}{ext}");
            // E.g. appending .ts to ./auth.d must not expose auth.d.ts.
            if !declaration(&candidate)
                && let Some(file) = self.probe(&candidate)?
            {
                return Ok(Some(file));
            }
        }
        Ok(None)
    }

    fn script(&mut self, dir: &str, spec: &str) -> Result<RepoPath, Failure> {
        if spec.is_empty()
            || spec.starts_with('/')
            || spec.contains("//")
            || spec.contains(['\0', '\\', ':', '#', '?', '%'])
        {
            return Err(Failure::InvalidSpecifier);
        }
        if !matches!(spec, "." | "..") && !spec.starts_with("./") && !spec.starts_with("../") {
            return Err(Failure::BareSpecifier);
        }
        let mut parts: Vec<_> = dir.split('/').filter(|s| !s.is_empty()).collect();
        for part in spec.split('/') {
            match part {
                "." | "" => {}
                ".." => {
                    parts.pop().ok_or(Failure::EscapesRoot)?;
                }
                _ => parts.push(part),
            }
        }
        let stem = parts.join("/");
        let directory = matches!(spec.rsplit('/').next(), Some("" | "." | ".."));
        if !directory {
            if declaration(&stem) {
                return Err(Failure::Declaration);
            }
            // The frontend also handles explicit .mts and .cts paths. Neither
            // suffix participates in extensionless file or index lookup.
            if stem.ends_with(".mts")
                || stem.ends_with(".cts")
                || EXTENSIONS.iter().any(|ext| stem.ends_with(ext))
            {
                return self.probe(&stem)?.ok_or(Failure::Missing);
            }
            if let Some(file) = self.extensions(&stem)? {
                return Ok(file);
            }
        }
        self.extensions(&child(&stem, "index"))?
            .ok_or(Failure::Missing)
    }

    fn python(&mut self, dir: &str, name: &str) -> Result<RepoPath, Failure> {
        if name.is_empty() {
            return Err(Failure::InvalidSpecifier);
        }
        let tail = name.trim_start_matches('.');
        let dots = name.len() - tail.len();
        if !tail.is_empty() && !tail.split('.').all(identifier) {
            return Err(Failure::InvalidSpecifier);
        }
        let mut base = String::new();
        if dots > 0 {
            // One dot denotes the containing package, even in __init__.py.
            let mut package = dir;
            for _ in 1..dots {
                package = package.rsplit_once('/').ok_or(Failure::EscapesRoot)?.0;
            }
            if package.is_empty() {
                return Err(Failure::EscapesRoot);
            }

            // The importer must belong to a regular package even when the
            // request climbs out of it. Only target-side traversal contributes
            // to `packages`. A failed anchor still records its negative probes.
            for end in dir.match_indices('/').map(|(i, _)| i).chain([dir.len()]) {
                self.python_file(&dir[..end], true)?;
            }
            if tail.is_empty() {
                return repo_path(&child(package, "__init__.py"));
            }
            base.push_str(package);
        }
        let mut parts = tail.split('.');
        let leaf = parts.next_back().ok_or(Failure::InvalidSpecifier)?;
        for part in parts {
            base = child(&base, part);
            let init = self.python_file(&base, true)?;
            self.packages.push(init);
        }
        self.python_file(&child(&base, leaf), false)
    }

    fn python_file(&mut self, base: &str, package_only: bool) -> Result<RepoPath, Failure> {
        if let Some(init) = self.probe(&child(base, "__init__.py"))? {
            return Ok(init);
        }
        if let Some(module) = self.probe(&format!("{base}.py"))? {
            return if package_only {
                Err(Failure::NotPackage(module))
            } else {
                Ok(module)
            };
        }
        Err(if self.resolver.directories.contains(base) {
            Failure::NamespacePackage(repo_path(base)?)
        } else {
            Failure::Missing
        })
    }
}

// Restrict this path-only lookup to unambiguous ASCII module components.
fn identifier(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|c| c == b'_' || c.is_ascii_alphabetic())
        && bytes.all(|c| c == b'_' || c.is_ascii_alphanumeric())
}

//! Bounded lookup of explicit runtime function exports in a single snapshot.

use super::{ConfiguredEdges, Failure, Resolution, Resolver};
use crate::{
    frontend::{Outcome, UastFrontend},
    symbols::{OtherExport, Symbols},
    ts::TypeScript,
};
use std::collections::{BTreeMap, BTreeSet};
use veryn_core::{
    evidence::UnknownCause,
    id::{RepoPath, SemanticKey},
    snapshot::{Language, Snapshot},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub importer: RepoPath,
    pub specifier: String,
    /// The public name requested of the selected module at this step.
    pub name: String,
    pub resolution: Resolution,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExportFailure {
    Path(Failure),
    Unindexable(UnknownCause),
    MissingExport,
    Opaque,
    Cycle,
    HopLimit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lookup {
    pub target: Result<SemanticKey, ExportFailure>,
    /// Includes the initial request and any failed path search.
    pub trace: Vec<Step>,
}

pub struct ExportGraph<'a> {
    pub(super) resolver: Resolver<'a>,
    index: BTreeMap<&'a RepoPath, Outcome>,
}

impl<'a> ExportGraph<'a> {
    /// One ordered frontend batch. Keep failures in the index so a failed
    /// winner can never be mistaken for an absent path.
    pub fn new(snapshot: &'a Snapshot) -> Self {
        let files: Vec<_> = snapshot
            .files()
            .iter()
            .filter(|(_, file)| file.language() != Language::Python)
            .map(|(path, file)| (path, file.text().as_bytes()))
            .collect();
        let outcomes = TypeScript.analyze(&files);
        Self {
            resolver: Resolver::new(snapshot),
            index: files
                .into_iter()
                .map(|(path, _)| path)
                .zip(outcomes)
                .collect(),
        }
    }

    pub fn index(&self, path: &RepoPath) -> Option<&Outcome> {
        self.index.get(path)
    }

    pub(super) fn importer_index(&self, path: &RepoPath) -> Result<&Symbols, ExportFailure> {
        self.resolver
            .check_access(path)
            .map_err(ExportFailure::Path)?;
        match self.index(path) {
            None if self.resolver.snapshot.files().contains_key(path) => {
                Err(ExportFailure::Path(Failure::WrongLanguage(path.clone())))
            }
            None => Err(ExportFailure::Path(Failure::MissingImporter)),
            Some(_) if super::declaration(path.as_str()) => {
                Err(ExportFailure::Path(Failure::Declaration))
            }
            Some(Err(cause)) => Err(ExportFailure::Unindexable(*cause)),
            Some(Ok(symbols)) => Ok(symbols),
        }
    }

    pub(super) fn importer_bytes(&self, path: &RepoPath) -> Result<&'a [u8], ExportFailure> {
        self.importer_index(path)?;
        self.resolver
            .snapshot
            .files()
            .get(path)
            .map(|file| file.text().as_bytes())
            .ok_or(ExportFailure::Path(Failure::MissingImporter))
    }

    /// Selecting the first module and reading a local key are free. Each
    /// named forwarding edge costs one hop, including an imported alias.
    pub fn resolve(
        &self,
        importer: &RepoPath,
        specifier: &str,
        name: &str,
        hop_limit: usize,
    ) -> Lookup {
        self.resolve_with_configured(
            importer,
            specifier,
            name,
            hop_limit,
            &ConfiguredEdges::default(),
        )
    }

    /// Consult explicit configuration dependencies at each reached request,
    /// including named forwards. A configured request stops the walk.
    pub fn resolve_with_configured(
        &self,
        importer: &RepoPath,
        specifier: &str,
        name: &str,
        hop_limit: usize,
        configured: &ConfiguredEdges,
    ) -> Lookup {
        let mut trace = Vec::new();
        let target = self.walk(
            importer.clone(),
            specifier,
            name,
            hop_limit,
            configured,
            &mut trace,
        );
        Lookup { target, trace }
    }

    fn walk<'g>(
        &'g self,
        mut importer: RepoPath,
        mut specifier: &'g str,
        mut name: &'g str,
        mut remaining: usize,
        configured: &ConfiguredEdges,
        trace: &mut Vec<Step>,
    ) -> Result<SemanticKey, ExportFailure> {
        let mut visited = BTreeSet::new();
        loop {
            let resolution = self
                .resolver
                .resolve(&importer, configured.request(&importer, specifier));
            let selected = resolution.target.clone();
            trace.push(Step {
                importer,
                specifier: specifier.to_owned(),
                name: name.to_owned(),
                resolution,
            });
            let module = selected.map_err(ExportFailure::Path)?;
            if !visited.insert((module.clone(), name)) {
                return Err(ExportFailure::Cycle);
            }
            let symbols = match self.index(&module) {
                Some(Ok(symbols)) => symbols,
                Some(Err(cause)) => return Err(ExportFailure::Unindexable(*cause)),
                None => return Err(ExportFailure::Unindexable(UnknownCause::SkippedFile)),
            };
            if let Some(key) = symbols.exports.get(name) {
                return Ok(key.clone());
            }
            match symbols.other_exports.get(name) {
                Some(OtherExport::Forward {
                    specifier: next,
                    imported_name,
                }) => {
                    remaining = remaining.checked_sub(1).ok_or(ExportFailure::HopLimit)?;
                    importer = module;
                    specifier = next;
                    name = imported_name;
                }
                Some(OtherExport::Opaque) => return Err(ExportFailure::Opaque),
                None if symbols.export_star && name != "default" => {
                    return Err(ExportFailure::Opaque);
                }
                None => return Err(ExportFailure::MissingExport),
            }
        }
    }
}

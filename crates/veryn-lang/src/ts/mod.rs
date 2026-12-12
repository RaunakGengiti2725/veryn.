//! TypeScript indexing and lowering without policy dependencies.
mod keys;
pub mod lower;
mod parse;
mod scope;

use crate::frontend::{self, Outcome, UastFrontend};
use veryn_core::{id::RepoPath, snapshot::Language};

pub struct TypeScript;

impl UastFrontend for TypeScript {
    fn language(&self) -> Language {
        Language::TypeScript
    }
    fn handles(&self, path: &RepoPath) -> bool {
        let name = path.as_str();
        [".ts", ".mts", ".cts"].iter().any(|ext| {
            name.strip_suffix(ext)
                .is_some_and(|stem| !stem.ends_with(".d"))
        })
    }
    fn analyze(&self, files: &[(&RepoPath, &[u8])]) -> Vec<Outcome> {
        frontend::worker(files, parse::index)
    }
}

#[cfg(test)]
fn test_index(source: &str) -> crate::symbols::Symbols {
    let path = RepoPath::new("src/index.ts").unwrap();
    TypeScript
        .analyze(&[(&path, source.as_bytes())])
        .remove(0)
        .unwrap()
}

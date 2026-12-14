//! TypeScript indexing and lowering without policy dependencies.
pub mod depth;
mod keys;
pub mod lower;
mod parse;
mod scope;

use crate::frontend::{self, Outcome, UastFrontend};
use veryn_core::{id::RepoPath, snapshot::Language};

pub struct TypeScript;

/// Whether a static property name can come from a numeric literal.
/// Match the normalization in lowering, including overflow to Infinity.
/// Signs are unary expressions and NaN is an identifier.
pub fn is_numeric_field(name: &str) -> bool {
    use oxc_syntax::number::ToJsString;

    name.parse::<f64>()
        .is_ok_and(|value| value >= 0.0 && value.to_js_string() == name)
}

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

#[test]
fn numeric_fields_round_trip_through_javascript_number_names() {
    for name in [
        "0",
        "1.5",
        "4294967296",
        "1e+21",
        "1e-7",
        "9007199254740992",
        "Infinity",
    ] {
        assert!(is_numeric_field(name), "{name}");
    }
    for name in [
        "id",
        "00",
        "+1",
        "-1",
        "-0",
        "1.0",
        "1e21",
        "9007199254740993",
        "NaN",
        "-Infinity",
        "inf",
    ] {
        assert!(!is_numeric_field(name), "{name}");
    }
}

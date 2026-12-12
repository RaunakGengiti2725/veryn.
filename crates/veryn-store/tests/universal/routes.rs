//! A classifier table that mirrors the grammar registry's suffix rules, injected into
//! project capture the same way the verifier injects the real one.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use veryn_core::id::RepoPath;
use veryn_core::snapshot::{GrammarId, SourceRoute};
use veryn_store::capture::ProjectOptions;

/// Each grammar id with its suffixes, matched ASCII case-insensitively.
pub const GRAMMARS: [(&str, &[&str]); 19] = [
    ("bash", &["sh", "bash"]),
    ("c", &["c", "h"]),
    ("cpp", &["cc", "cpp", "cxx", "hh", "hpp", "hxx"]),
    ("csharp", &["cs"]),
    ("dart", &["dart"]),
    ("elixir", &["ex", "exs"]),
    ("go", &["go"]),
    ("java", &["java"]),
    ("javascript", &["js", "jsx", "mjs", "cjs"]),
    ("kotlin", &["kt", "kts"]),
    ("lua", &["lua"]),
    ("php", &["php", "phtml"]),
    ("python", &["py", "pyi"]),
    ("ruby", &["rb"]),
    ("rust", &["rs"]),
    ("scala", &["scala", "sc"]),
    ("swift", &["swift"]),
    ("tsx", &["tsx"]),
    ("typescript", &["ts", "mts", "cts"]),
];

/// Declaration suffixes, checked first, ASCII case-insensitively.
pub const DECLARATION_SUFFIXES: [&str; 3] = [".d.ts", ".d.mts", ".d.cts"];

pub fn grammar(id: &str) -> GrammarId {
    GrammarId::new(id).unwrap()
}

/// The table's route for a path: declaration first, then uppercase `.C`/`.H` as C++,
/// then registered suffixes.
pub fn classify(path: &RepoPath) -> Option<SourceRoute> {
    let name = path.as_str().rsplit('/').next().unwrap();
    let lower = name.to_ascii_lowercase();
    if DECLARATION_SUFFIXES.iter().any(|s| lower.ends_with(s)) {
        return Some(SourceRoute::Declaration);
    }
    let (_, suffix) = name.rsplit_once('.')?;
    if matches!(suffix, "C" | "H") {
        return Some(SourceRoute::Grammar(grammar("cpp")));
    }
    GRAMMARS
        .iter()
        .find(|(_, suffixes)| suffixes.iter().any(|s| s.eq_ignore_ascii_case(suffix)))
        .map(|(id, _)| SourceRoute::Grammar(grammar(id)))
}

pub fn options() -> ProjectOptions {
    ProjectOptions::new(Arc::new(classify))
}

/// Options whose classifier records how often it saw each path.
pub fn counting_options() -> (ProjectOptions, Arc<Mutex<BTreeMap<String, usize>>>) {
    let counts = Arc::new(Mutex::new(BTreeMap::new()));
    let log = Arc::clone(&counts);
    let options = ProjectOptions::new(Arc::new(move |path: &RepoPath| {
        *log.lock()
            .unwrap()
            .entry(path.as_str().to_owned())
            .or_insert(0) += 1;
        classify(path)
    }));
    (options, counts)
}

/// Options whose classifier claims nothing, counting calls.
pub fn silent_options() -> (ProjectOptions, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&calls);
    let options = ProjectOptions::new(Arc::new(move |_: &RepoPath| {
        count.fetch_add(1, Ordering::SeqCst);
        None
    }));
    (options, calls)
}

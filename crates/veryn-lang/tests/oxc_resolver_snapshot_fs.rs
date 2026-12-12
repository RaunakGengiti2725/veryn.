//! Workspace contract for snapshot lookup and the local TypeScript index.
//! The external resolver experiment runs in a separate dependency graph.
use veryn_core::{
    id::RepoPath,
    ir::Callee,
    snapshot::{FileEntry, Language, PolicySource, Snapshot},
};
use veryn_lang::{
    frontend::UastFrontend,
    resolve::{Failure, Request, Resolver},
    symbols::Symbols,
    ts::TypeScript,
};

const MAIN: &str = "src/main.ts";
const GUARD: &str = "export function guard() {}";
const OTHER: &str = "export function other() {}";

fn path(s: &str) -> RepoPath {
    RepoPath::new(s).unwrap()
}

fn snapshot(extra: &[(&str, &str)]) -> Snapshot {
    let main = (
        MAIN,
        "import { guard as check } from './auth'; export function run() { check(); }",
    );
    let files = std::iter::once(main)
        .chain(extra.iter().copied())
        .map(|(name, text)| (path(name), FileEntry::new(text, Language::TypeScript)))
        .collect();
    Snapshot::new(
        files,
        Default::default(),
        Default::default(),
        PolicySource::new(path("policy.toml"), ""),
    )
}

fn index(s: &Snapshot, path: &RepoPath) -> Symbols {
    let bytes = s.files()[path].text().as_bytes();
    TypeScript.analyze(&[(path, bytes)]).remove(0).unwrap()
}

#[test]
fn oxc_resolver_snapshot_fs_local_exports_do_not_trigger_path_fallback() {
    for (source, exported) in [(OTHER, false), (GUARD, true)] {
        let s = snapshot(&[("src/auth.ts", source), ("src/auth/index.ts", GUARD)]);
        let main = path(MAIN);
        let symbols = index(&s, &main);
        assert_eq!(symbols.calls.len(), 1);
        let Some(Callee::Import {
            specifier,
            imported_name,
            member_path,
        }) = &symbols.calls[0].resolved
        else {
            panic!("expected a statically named import");
        };
        assert_eq!(specifier, "./auth");
        assert_eq!(imported_name, "guard");
        assert!(member_path.is_empty());
        let result = Resolver::new(&s).resolve(&main, Request::Script(specifier));
        assert!(result.missing.is_empty());
        let target = result.target.unwrap();
        assert_eq!(target, path("src/auth.ts"));
        let exports = index(&s, &target).exports;
        assert_eq!(exports.contains_key("other"), !exported);
        let guard = exports.get(imported_name);
        assert_eq!(guard.is_some(), exported);
        if let Some(key) = guard {
            assert_eq!(key.repo_path(), &target);
            assert_eq!(key.qualified_symbol(), "guard");
        }
        assert!(
            index(&s, &path("src/auth/index.ts"))
                .exports
                .contains_key("guard")
        );
    }
}

#[test]
fn oxc_resolver_snapshot_fs_index_only_missing_and_escape() {
    let s = snapshot(&[("src/auth/index.ts", GUARD)]);
    let main = path(MAIN);
    let resolver = Resolver::new(&s);
    let lookup = |spec| resolver.resolve(&main, Request::Script(spec));
    let target = lookup("./auth").target.unwrap();
    assert_eq!(target, path("src/auth/index.ts"));
    assert!(index(&s, &target).exports.contains_key("guard"));
    assert_eq!(lookup("../../outside").target, Err(Failure::EscapesRoot));
    assert_eq!(lookup("auth").target, Err(Failure::BareSpecifier));
    let empty = snapshot(&[]);
    let absent = Resolver::new(&empty).resolve(&main, Request::Script("./auth"));
    assert_eq!(absent.target, Err(Failure::Missing));
    assert!(absent.missing.contains(&path("src/auth.ts")));
    assert!(absent.missing.contains(&target));
    assert_eq!(lookup("./auth").target, Ok(target));
}

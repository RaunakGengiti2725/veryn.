//! JS-TRY-FOR part 2: JavaScript shares the ES module export model with
//! TypeScript. For identical text the JavaScript export table equals the
//! TypeScript one (names, targets, star and completeness). CommonJS exports
//! are not modeled: each form leaves the table incomplete and never yields an
//! export-matched entry for the CommonJS name.
use veryn_core::id::RepoPath;
use veryn_lang::{
    shared::{
        lower,
        scope::{ExportGap, ExportTable, Exported},
    },
    universal::Grammar,
};

fn table(g: Grammar, src: &str) -> ExportTable {
    lower::lower(g, &RepoPath::new("demo").unwrap(), src.as_bytes())
        .unwrap()
        .inventory
        .exports
}

fn twin(src: &str) -> ExportTable {
    let js = table(Grammar::Javascript, src);
    assert_eq!(js, table(Grammar::Typescript, src), "{src}");
    js
}

fn names(t: &ExportTable) -> Vec<(&str, Exported)> {
    t.names.iter().map(|(k, v)| (&**k, v.clone())).collect()
}

#[test]
fn js_export_table_equals_ts() {
    use Exported::{Definition, Opaque};
    for (src, expected, star) in [
        (
            "export function run(a){g(a);}",
            vec![("run", Definition(0))],
            false,
        ),
        (
            "export const run = 1;",
            vec![("run", Opaque(ExportGap::NotFunction))],
            false,
        ),
        (
            "export let run = 1;",
            vec![("run", Opaque(ExportGap::NotFunction))],
            false,
        ),
        (
            "export default function run(a){g(a);}",
            vec![("default", Definition(0))],
            false,
        ),
        (
            "function a(x){g(x);}\nexport { a as b };",
            vec![("b", Definition(0))],
            false,
        ),
        ("export * from \"./m.js\";", vec![], true),
        (
            "export { x } from \"./m.js\";",
            vec![("x", Opaque(ExportGap::Forward))],
            false,
        ),
        (
            "export async function run(a){g(a);}",
            vec![("run", Definition(0))],
            false,
        ),
        ("function run(a){g(a);}", vec![], false),
    ] {
        let t = twin(src);
        assert_eq!(names(&t), expected, "{src}");
        assert_eq!(t.star, star, "{src}");
        assert!(t.complete, "{src}");
    }
}

#[test]
fn js_commonjs_never_export_matched() {
    // Measured: every CommonJS form leaves the table incomplete, and `run`
    // is never a Definition. A mixed file also demotes its ES export.
    for (src, expected) in [
        ("function run(a){g(a);}\nmodule.exports = { run };", vec![]),
        ("exports.run = function(a){g(a);};", vec![]),
        ("function run(a){g(a);}\nmodule.exports.run = run;", vec![]),
        (
            "function run(a){g(a);}\nObject.defineProperty(exports, \"run\", { value: run });",
            vec![],
        ),
        (
            "export function run(a){g(a);}\nmodule.exports.run = run;",
            vec![("run", Exported::Opaque(ExportGap::Incomplete))],
        ),
        (
            "export function other(a){g(a);}\nfunction run(a){g(a);}\nmodule.exports = { run };",
            vec![("other", Exported::Opaque(ExportGap::Incomplete))],
        ),
    ] {
        let t = twin(src);
        assert!(!t.complete, "{src}");
        assert!(!t.star, "{src}");
        assert_eq!(names(&t), expected, "{src}");
        assert!(
            !matches!(t.names.get("run"), Some(Exported::Definition(_))),
            "{src}"
        );
    }
}

#[test]
fn js_conformance_cases_export_every_entry() {
    let file = |f: &str| {
        std::fs::read(format!(
            "{}/../../fixtures/conformance/{f}",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap()
    };
    let path = RepoPath::new("cases").unwrap();
    let js = lower::lower(Grammar::Javascript, &path, &file("javascript/cases.js"))
        .unwrap()
        .inventory
        .exports;
    let ts = lower::lower(Grammar::Typescript, &path, &file("typescript/cases.ts"))
        .unwrap()
        .inventory
        .exports;
    assert!(js.complete && !js.star);
    assert_eq!(js.names.len(), 20);
    assert!(
        js.names
            .values()
            .all(|e| matches!(e, Exported::Definition(_)))
    );
    // The same 20 entry names as the TypeScript twin file.
    assert_eq!(
        js.names.keys().collect::<Vec<_>>(),
        ts.names.keys().collect::<Vec<_>>()
    );
}

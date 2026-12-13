use std::{env, fs, path::Path, sync::Once};

#[path = "readme_matrix/render.rs"]
mod render;

use render::render;

const BLOCKERS: &str = "docs/conformance-blockers.md";
const BEGIN: &str = "<!-- veryn:matrix:begin -->\n";
const END: &str = "<!-- veryn:matrix:end -->";

const SAMPLE: &str = "\
lane\tscenario\tstate\tdetail
z/ts\tjoin\tPassed\t
a/go\talias\tNotRun\tpending
z/ts\talias\tPassed\t
a/go\tjoin\tPassed\t
lane a/go: Passed=1 Failed=0 Unsupported=0 NotRun=1
lane z/ts: Passed=2 Failed=0 Unsupported=0 NotRun=0
total 4: Passed=3 Failed=0 Unsupported=0 NotRun=1
";

fn block_matches(actual: &str, expected: &str) -> bool {
    actual == expected
}

fn split_readme(text: &str) -> (&str, &str, &str) {
    assert_eq!(text.matches("<!-- veryn:matrix:").count(), 2);
    let (prefix, rest) = text.split_once(BEGIN).expect("missing matrix begin marker");
    let (actual, suffix) = rest.split_once(END).expect("missing matrix end marker");
    (prefix, actual, suffix)
}

fn generated(root: &Path) -> render::Rendered {
    let expected = render::from_root(root).unwrap();
    if env::var("VERYN_BLESS_README").as_deref() == Ok("1") {
        // Either drift test can be run alone or both can run in parallel.
        static BLESS: Once = Once::new();
        BLESS.call_once(|| {
            let path = root.join("README.md");
            let text = fs::read_to_string(&path).unwrap();
            let (prefix, _, suffix) = split_readme(&text);
            fs::write(root.join(BLOCKERS), &expected.blockers).unwrap();
            fs::write(
                path,
                format!("{prefix}{BEGIN}{}{END}{suffix}", expected.readme),
            )
            .unwrap();
        });
        panic!("README matrix rewritten; rerun without VERYN_BLESS_README");
    }
    expected
}

#[test]
fn readme_matrix_block_is_current() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let expected = generated(&root);
    let text = fs::read_to_string(root.join("README.md")).unwrap();
    let (_, actual, _) = split_readme(&text);
    assert!(
        block_matches(actual, &expected.readme),
        "README matrix differs from fixtures/conformance/matrix.tsv"
    );
}

#[test]
fn readme_matrix_blockers_doc_is_current() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let expected = generated(&root);
    assert_eq!(
        fs::read_to_string(root.join(BLOCKERS)).unwrap(),
        expected.blockers
    );
}

#[test]
fn readme_matrix_blockers_list_every_non_passed_cell() {
    let input = "\
lane\tscenario\tstate\tdetail
z/ts\tjoin\tPassed\t
a/go\talias\tNotRun\tpending
z/ts\talias\tPassed\t
b/js\tjoin\tUnsupported\tmissing join
a/go\tjoin\tFailed\tunexpected count
b/js\talias\tUnsupported\tmissing alias
lane a/go: Passed=0 Failed=1 Unsupported=0 NotRun=1
lane b/js: Passed=0 Failed=0 Unsupported=2 NotRun=0
lane z/ts: Passed=2 Failed=0 Unsupported=0 NotRun=0
total 6: Passed=2 Failed=1 Unsupported=2 NotRun=1
";
    let actual = render(input).unwrap();
    assert_eq!(
        actual.blockers,
        "\
Generated from fixtures/conformance/matrix.tsv. Do not edit by hand.

## a/go

- alias: NotRun. pending
- join: Failed. unexpected count

## b/js

- join: Unsupported. missing join
- alias: Unsupported. missing alias
"
    );
    assert!(
        actual
            .readme
            .contains("| join | P | F | U |\n| alias | P | - | U |\n")
    );
    assert!(
        actual
            .readme
            .ends_with("Blockers for every cell that did not pass: docs/conformance-blockers.md\n")
    );
    let passed = SAMPLE
        .replace("NotRun\tpending", "Passed\t")
        .replace("NotRun=1", "NotRun=0")
        .replace("Passed=1", "Passed=2")
        .replace("Passed=3", "Passed=4");
    assert_eq!(
        render(&passed).unwrap().blockers,
        "Generated from fixtures/conformance/matrix.tsv. Do not edit by hand.\n\nNo blockers.\n"
    );
}

#[test]
fn readme_matrix_rejects_unsafe_detail() {
    rejects(
        &SAMPLE.replace("NotRun\tpending", "Failed\t"),
        "empty detail",
    );
    for detail in ["`code`", "<tag", "end>"] {
        rejects(&SAMPLE.replace("pending", detail), "unsafe detail");
    }
    rejects(&SAMPLE.replace("pending", "Tier 1"), "promotion claim");
}

#[test]
fn readme_matrix_whitespace_is_significant() {
    let block = render(SAMPLE).unwrap().readme;
    assert!(!block_matches(&format!("\n{block}"), &block));
    assert!(!block_matches(block.trim_end(), &block));
}

fn rejects(input: &str, rule: &str) {
    let error = render(input).unwrap_err();
    assert!(error.contains(rule), "expected {rule}, got {error}");
}

#[test]
fn readme_matrix_parses_strictly() {
    for (old, new, rule) in [
        ("scenario", "test", "header"),
        ("Passed\t\n", "Passed\n", "four fields"),
        ("pending", "pending\textra", "four fields"),
        ("Passed", "Pass", "unknown state"),
        ("z/ts\talias", "z/ts\tjoin", "duplicate"),
        ("lane a/go: Passed=1", "lane a/go: Passed=2", "summary"),
        ("total 4", "total 5", "total"),
        ("Passed=3", "Passed=2", "total"),
        ("a/go\talias", "a/go\tother", "scenario set"),
        ("z/ts\tjoin", "z/ts\t", "empty"),
    ] {
        rejects(&SAMPLE.replacen(old, new, 1), rule);
    }
    rejects(&format!("{SAMPLE}unexpected\n"), "unrecognized");
    rejects(SAMPLE.split("total ").next().unwrap(), "total");
    rejects(
        &SAMPLE.replace("lane a/go: Passed=1 Failed=0 Unsupported=0 NotRun=1\n", ""),
        "summary",
    );
    rejects("lane\tscenario\tstate\tdetail\n", "no rows");
}

#[test]
fn readme_matrix_missing_lane_is_an_error() {
    rejects(
        &SAMPLE.replace("a/go\talias\tNotRun\tpending\n", ""),
        "scenario set",
    );
}

#[test]
fn readme_matrix_tier1_requires_every_scenario() {
    for (state, counts, cells) in [
        ("NotRun", "Failed=0 Unsupported=0 NotRun=1", "0 | 0 | 1"),
        ("Failed", "Failed=1 Unsupported=0 NotRun=0", "1 | 0 | 0"),
        (
            "Unsupported",
            "Failed=0 Unsupported=1 NotRun=0",
            "0 | 1 | 0",
        ),
    ] {
        let input = SAMPLE
            .replace("\tNotRun\t", &format!("\t{state}\t"))
            .replace("Failed=0 Unsupported=0 NotRun=1", counts);
        let block = render(&input).unwrap().readme;
        assert!(block.contains("| z/ts | all passed | 2 | 0 | 0 | 0 |"));
        assert!(block.contains(&format!("| a/go | coverage only | 1 | {cells} |")));
    }
}

#[test]
fn readme_matrix_is_deterministic() {
    let output = render(SAMPLE).unwrap();
    assert_eq!(output, render(SAMPLE).unwrap());
    let block = output.readme;
    assert!(block.contains("| Scenario | z/ts | a/go |"));
    assert!(block.contains("| join | P | P |\n| alias | P | - |\n"));
}

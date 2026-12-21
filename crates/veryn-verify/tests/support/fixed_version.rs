//! Report text with a fixed analyzer version, for tests that pin the hash of a
//! whole report. A release changes `analyzer.version` and nothing else, so
//! such a pin holds across releases and still moves with every other change.

/// The version that the pinned hashes were measured with. It never follows the
/// version of the package.
pub const PINNED: &str = "0.0.0";

/// `report` with the running version replaced by [`PINNED`]. `places` is the
/// exact number of analyzer objects in the text.
pub fn fixed_version(report: &str, places: usize) -> String {
    replace_version(report, env!("CARGO_PKG_VERSION"), PINNED, places)
}

/// Replaces `from` by `to` in the `version` of every `analyzer` object, in
/// pretty or compact text. All other bytes stay. Quotes inside a JSON string
/// are escaped, so no string value can look like the key.
///
/// Panics if an analyzer object has another shape or another version, or if
/// the number of objects is not `places`.
pub fn replace_version(report: &str, from: &str, to: &str, places: usize) -> String {
    let from = format!("\"{from}\"");
    let mut out = String::with_capacity(report.len());
    let mut rest = report;
    let mut found = 0;
    while let Some(at) = rest.find("\"analyzer\":") {
        let mut tail = &rest[at..];
        for token in [
            "\"analyzer\":",
            "{",
            "\"name\":",
            "\"veryn-cold\"",
            ",",
            "\"version\":",
        ] {
            tail = tail
                .trim_start()
                .strip_prefix(token)
                .unwrap_or_else(|| panic!("analyzer object without {token}"));
        }
        tail = tail.trim_start();
        out.push_str(&rest[..rest.len() - tail.len()]);
        rest = tail
            .strip_prefix(from.as_str())
            .unwrap_or_else(|| panic!("analyzer version is not {from}"));
        out.push('"');
        out.push_str(to);
        out.push('"');
        found += 1;
    }
    out.push_str(rest);
    assert_eq!(found, places, "analyzer objects in the report");
    out
}

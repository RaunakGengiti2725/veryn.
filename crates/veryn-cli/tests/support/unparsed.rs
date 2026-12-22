//! The three TypeScript fixtures whose only handler file does not parse. The sink of
//! their policy matches no call, so the binary writes the project report. The deep
//! report inside it must still be the reviewed one, byte for byte.
use serde_json::{Value, json};
use std::path::Path;

pub const UNPARSED: [&str; 3] = [
    "u_parse_error_fatal",
    "u_parse_error_recovered",
    "u_parse_error_semantic",
];

/// The deep report in the JSON output for a fixture, compact or pretty: the whole output,
/// or for the three fixtures above the embedded report, moved to the outer margin.
#[allow(dead_code)]
pub fn deep_report(root: &Path, output: &str) -> String {
    let name = root.file_name().unwrap().to_str().unwrap();
    if !UNPARSED.contains(&name) {
        return output.to_owned();
    }
    let report: Value = serde_json::from_str(output).unwrap();
    assert_eq!(report["schema"], "veryn.analysis/1", "{name}");
    assert!(report.get("shared").is_none(), "{name}");
    assert_eq!(
        report["coverage"]["unmatched_policy_entries"],
        json!([{"kind": "sink", "index": 0, "callee": "./db.db.query", "reason": "no_site"}]),
        "{name}"
    );
    let (open, close) = if output.starts_with("{\n") {
        ("\n  \"analysis\": ", ",\n  \"coverage\": ")
    } else {
        ("\"analysis\":", ",\"coverage\":{\"matching_available\":")
    };
    let (_, rest) = output.split_once(open).unwrap();
    let (deep, _) = rest.split_once(close).unwrap();
    deep.replace("\n  ", "\n") + "\n"
}

//! The syntax-only view records the reason at the same token as the observation.
use serde_json::{Value, json};
use std::{
    fs,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

fn report(s: &str) -> Value {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root =
        std::env::temp_dir().join(format!("veryn-parse-trace-{}-{stamp}", std::process::id()));
    fs::create_dir(&root).unwrap();
    fs::write(root.join("a.kt"), s).unwrap();
    fs::write(
        root.join("policy.toml"),
        r#"schema_version = 0
[[sink]]
callee = { lang = "kotlin", name = "sink" }
action = "publish"
resource = "arg:0"
"#,
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_veryn"))
        .arg("analyze")
        .arg(root)
        .arg("--format=json")
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn cli_parse_error_sink_listed() {
    let control = report("class C {\n companion object {\n  fun m() { sink(1) }\n }\n}\n");
    let broken = report("class C { companion object { fun m() { sink(1) } } }");
    for r in [&control, &broken] {
        assert_eq!(r["syntax_sinks"].as_array().unwrap().len(), 1, "{r}");
        assert_eq!(r["coverage"]["files"][0]["sink_sites"], 1);
    }
    let sink = &broken["syntax_sinks"][0];
    assert_eq!(sink["callee"], "sink");
    assert_eq!(sink["at"], "a.kt:1:40");
    assert_eq!(sink["state"], json!({"Unknown":["UnsupportedLanguage"]}));
    let file = &broken["coverage"]["files"][0];
    assert!(
        file["causes"]
            .as_array()
            .unwrap()
            .contains(&json!("ParseError"))
    );
    assert!(
        file["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["cause"] == "ParseError" && d["at"] == sink["at"])
    );
}

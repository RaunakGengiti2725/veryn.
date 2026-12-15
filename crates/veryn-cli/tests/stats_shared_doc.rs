use serde_json::Value;

const DOC: &str = include_str!("../../../docs/stats.md");
const SECTION_HEADING: &str = "## Shared route";

fn shared_subsection(doc: &str) -> Result<&str, String> {
    let start = doc
        .find(SECTION_HEADING)
        .ok_or_else(|| format!("missing section {SECTION_HEADING:?}"))?;
    let rest = &doc[start..];
    let after_heading = &rest[SECTION_HEADING.len()..];
    let end = after_heading
        .find("\n## ")
        .map_or(rest.len(), |offset| SECTION_HEADING.len() + offset);
    Ok(&rest[..end])
}

fn extract_json_excerpt(section: &str) -> Result<String, String> {
    let mut blocks = Vec::new();
    let mut in_json = false;
    let mut current = Vec::new();
    for line in section.lines() {
        if !in_json && line.trim() == "```json" {
            in_json = true;
            current.clear();
        } else if in_json && line.trim() == "```" {
            blocks.push(current.join("\n"));
            current.clear();
            in_json = false;
        } else if in_json {
            current.push(line);
        }
    }
    match blocks.len() {
        1 => Ok(blocks.remove(0)),
        n => Err(format!(
            "expected exactly 1 json excerpt in {SECTION_HEADING}, found {n}"
        )),
    }
}

fn expect_u64(value: &Value, expected: u64, path: &str) -> Result<(), String> {
    match value.as_u64() {
        Some(actual) if actual == expected => Ok(()),
        Some(actual) => Err(format!("{path}: expected {expected}, got {actual}")),
        None => Err(format!("{path}: expected integer {expected}, got {value}")),
    }
}

fn expect_str(value: &Value, expected: &str, path: &str) -> Result<(), String> {
    match value.as_str() {
        Some(actual) if actual == expected => Ok(()),
        Some(actual) => Err(format!("{path}: expected {expected:?}, got {actual:?}")),
        None => Err(format!("{path}: expected string {expected:?}, got {value}")),
    }
}

fn check_example_value(v: &Value) -> Result<(), String> {
    let root = v
        .as_object()
        .ok_or_else(|| "top-level excerpt must be a JSON object".to_owned())?;
    let overall = root
        .get("obligations_by_state")
        .ok_or_else(|| "missing top-level obligations_by_state".to_owned())?;
    expect_u64(
        &overall["EstablishedUnderModel"],
        1,
        "obligations_by_state.EstablishedUnderModel",
    )?;
    expect_u64(&overall["Unknown"], 2, "obligations_by_state.Unknown")?;

    let shared = root
        .get("shared")
        .and_then(Value::as_object)
        .ok_or_else(|| "missing top-level shared object".to_owned())?;
    let file_a = shared
        .get("src/a.py")
        .ok_or_else(|| "missing shared[\"src/a.py\"]".to_owned())?;
    if file_a.get("obligations_by_state").is_some() {
        return Err(
            "obligations_by_state must not be placed directly on shared[\"src/a.py\"]".to_owned(),
        );
    }
    expect_str(&file_a["grammar"], "python", "shared.src/a.py.grammar")?;
    expect_u64(
        &file_a["report"]["obligations"],
        2,
        "shared.src/a.py.report.obligations",
    )?;
    expect_u64(&file_a["unmatched"], 1, "shared.src/a.py.unmatched")?;
    expect_u64(
        &file_a["unmatched_by_cause"]["UnsupportedConstruct"],
        1,
        "shared.src/a.py.unmatched_by_cause.UnsupportedConstruct",
    )?;

    let file_z = shared
        .get("z.py")
        .ok_or_else(|| "missing shared[\"z.py\"]".to_owned())?;
    expect_str(&file_z["failure"], "Compile", "shared.z.py.failure")?;
    Ok(())
}

fn check_fields(section: &str) -> Result<(), String> {
    let prose: String = {
        let mut fenced = false;
        let mut lines = Vec::new();
        for line in section.lines() {
            if line.starts_with("```") {
                fenced = !fenced;
                continue;
            }
            if !fenced {
                lines.push(line);
            }
        }
        lines.join("\n")
    };
    let required = [
        "`shared`",
        "`obligations_by_state`",
        "`deep`",
        "`grammar`",
        "`failure`",
        "`report`",
        "`unmatched`",
        "`unmatched_by_cause`",
        "../crates/veryn-cli/src/stats.rs",
        "partial",
        "sites",
        "cause occurrences",
    ];
    for token in required {
        if !prose.contains(token) {
            return Err(format!(
                "missing required token {token:?} in {SECTION_HEADING}"
            ));
        }
    }
    Ok(())
}

fn validate_shared_section(doc: &str) -> Result<(), String> {
    let section = shared_subsection(doc)?;
    check_fields(section)?;
    let raw = extract_json_excerpt(section)?;
    let parsed: Value =
        serde_json::from_str(&raw).map_err(|e| format!("invalid JSON excerpt: {e}"))?;
    check_example_value(&parsed)?;
    Ok(())
}

#[test]
fn stats_shared_doc_example() {
    let section = shared_subsection(DOC).unwrap();
    let raw = extract_json_excerpt(section).unwrap();
    let parsed: Value = serde_json::from_str(&raw).unwrap();
    check_example_value(&parsed).unwrap();
}

#[test]
fn stats_shared_doc_fields() {
    let section = shared_subsection(DOC).unwrap();
    check_fields(section).unwrap();
}

#[test]
fn stats_shared_doc_rejects_drift() {
    validate_shared_section(DOC).unwrap();

    // 1. Replacing the unmatched count with zero must be rejected.
    let zero_unmatched = DOC.replacen("\"unmatched\": 1", "\"unmatched\": 0", 1);
    assert_ne!(zero_unmatched, DOC);
    assert!(
        validate_shared_section(&zero_unmatched).is_err(),
        "zero replacing unmatched count must be rejected"
    );

    // 2. Moving top-level obligations_by_state into the per-file object must be rejected.
    let section = shared_subsection(DOC).unwrap();
    let excerpt = extract_json_excerpt(section).unwrap();
    let moved_json = r#"{
  "shared": {
    "src/a.py": {
      "obligations_by_state": {
        "EstablishedUnderModel": 1,
        "Unknown": 2
      },
      "grammar": "python",
      "report": {
        "obligations": 2
      },
      "unmatched": 1,
      "unmatched_by_cause": {
        "UnsupportedConstruct": 1
      }
    },
    "z.py": {
      "failure": "Compile"
    }
  }
}"#;
    let moved_doc = DOC.replacen(&excerpt, moved_json, 1);
    assert_ne!(moved_doc, DOC);
    assert!(
        validate_shared_section(&moved_doc).is_err(),
        "moving total into per-file object must be rejected"
    );

    // 3. Replacing src/a.py with an invented path must be rejected.
    let invented_path = DOC.replacen("\"src/a.py\"", "\"src/other.py\"", 1);
    assert_ne!(invented_path, DOC);
    assert!(
        validate_shared_section(&invented_path).is_err(),
        "invented path replacing src/a.py must be rejected"
    );

    // 4. Changing z.py failure must be rejected.
    let changed_failure = DOC.replacen("\"failure\": \"Compile\"", "\"failure\": \"Panic\"", 1);
    assert_ne!(changed_failure, DOC);
    assert!(
        validate_shared_section(&changed_failure).is_err(),
        "changed failure must be rejected"
    );

    // 5. Renaming a field must be rejected.
    let renamed_field = DOC.replace("unmatched_by_cause", "unmatched_causes");
    assert_ne!(renamed_field, DOC);
    assert!(
        validate_shared_section(&renamed_field).is_err(),
        "renamed field must be rejected"
    );

    // 6. Quoting an integer count must be rejected.
    let quoted_count = DOC.replacen("\"unmatched\": 1", "\"unmatched\": \"1\"", 1);
    assert_ne!(quoted_count, DOC);
    assert!(
        validate_shared_section(&quoted_count).is_err(),
        "quoted count must be rejected"
    );

    // 7. A reordered JSON object must pass.
    let reordered_json = r#"{
  "shared": {
    "z.py": {
      "failure": "Compile"
    },
    "src/a.py": {
      "unmatched_by_cause": {
        "UnsupportedConstruct": 1
      },
      "unmatched": 1,
      "report": {
        "obligations": 2
      },
      "grammar": "python"
    }
  },
  "obligations_by_state": {
    "Unknown": 2,
    "EstablishedUnderModel": 1
  }
}"#;
    let reordered_doc = DOC.replacen(&excerpt, reordered_json, 1);
    assert_ne!(reordered_doc, DOC);
    validate_shared_section(&reordered_doc).unwrap();
}

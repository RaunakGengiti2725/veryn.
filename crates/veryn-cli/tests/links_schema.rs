#[path = "support/schema.rs"]
mod schema;

use schema::Schema;
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs,
    path::Path,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

fn run(rpc: bool, fixture: Option<&Path>, unsupported: bool) -> Value {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "links-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    if let Some(dir) = fixture {
        for file in fs::read_dir(dir).unwrap().map(Result::unwrap) {
            fs::copy(file.path(), root.join(file.file_name())).unwrap();
        }
    }
    if unsupported {
        fs::write(root.join("example.kt"), "fun example() {}\n").unwrap();
    }
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_veryn"));
    cmd.arg("links");
    if rpc {
        cmd.arg("--rpc");
    }
    let out = cmd.arg(root).output().unwrap();
    assert!(out.status.success(), "{out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

fn labels(node: &Value) -> BTreeSet<&str> {
    node["enum"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap())
        .collect()
}

// The extractors write string literals rather than a public enum.
fn source_labels(root: &Value, rpc: bool) {
    let props = &root["properties"];
    let source = if rpc {
        include_str!("../../veryn-lang/src/links/rpc.rs")
    } else {
        include_str!("../../veryn-lang/src/links.rs")
    };
    let literals = |prefix: &str| {
        source
            .lines()
            .filter_map(|line| line.trim().strip_prefix(prefix)?.split('"').nth(1))
            .collect::<BTreeSet<_>>()
    };
    assert_eq!(
        labels(&props["link"]["items"]["properties"]["status"]),
        literals("status: ")
            .union(&literals("link.status = "))
            .copied()
            .collect()
    );
    if rpc {
        for key in ["link", "unmatched"] {
            assert_eq!(
                labels(&props[key]["items"]["properties"]["kind"]),
                literals("kind: ")
            );
        }
    }
    let check = |key: &str, pairs: BTreeSet<(&str, &str)>| {
        let mut actual = BTreeSet::new();
        for branch in props[key]["items"]["oneOf"].as_array().unwrap() {
            let record = &branch["properties"];
            for status in labels(&record["status"]) {
                for cause in labels(&record["cause"]) {
                    assert_eq!(status == "unknown", !cause.is_empty());
                    actual.insert((status, cause));
                }
            }
        }
        assert_eq!(actual, pairs, "{key}");
    };
    let tuples = |text: &'static str| {
        text.lines()
            .filter_map(|line| {
                let mut words = line.trim().strip_prefix("(\"")?.split('"');
                let status = words.next()?;
                let cause = words.nth(1)?;
                Some((status, cause))
            })
            .collect::<BTreeSet<_>>()
    };
    if rpc {
        check("rpc_server", tuples(source));
        for (key, ty) in [
            ("rpc_client", "RpcClient"),
            ("producer", "Producer"),
            ("consumer", "Consumer"),
        ] {
            let mut pairs = BTreeSet::new();
            for text in [
                include_str!("../../veryn-lang/src/links/rpc/extract.rs"),
                include_str!("../../veryn-lang/src/links/rpc/typed.rs"),
            ] {
                for block in text.split(&format!("{ty} {{")).skip(1) {
                    let field =
                        |name: &str| block.split_once(name).unwrap().1.split('"').nth(1).unwrap();
                    pairs.insert((field("status:"), field("cause:")));
                }
            }
            check(key, pairs);
        }
    } else {
        for text in [
            include_str!("../../veryn-lang/src/links/extract.rs"),
            include_str!("../../veryn-lang/src/links/wave1.rs"),
        ] {
            let mut pairs = tuples(
                text.split_once("fn status(")
                    .unwrap()
                    .1
                    .split_once("\n}")
                    .unwrap()
                    .0,
            );
            check("route", pairs.clone());
            // Both client constructors pass mounted=false.
            assert!(pairs.remove(&("unknown", "UnresolvedMount")));
            check("client", pairs);
        }
    }
}

fn controls(schema: &mut Schema, doc: &Value) {
    let original = schema.root.clone();
    let mut changed = doc.clone();
    changed["coverage"]
        .as_object_mut()
        .unwrap()
        .remove("scanned");
    assert!(!schema.accepts(&changed));
    schema.root["properties"]["coverage"]["required"] = json!([]);
    assert!(schema.accepts(&changed));
    schema.root = original.clone();
    schema.root["additionalProperties"] = json!(true);
    assert!(!schema.accepts(doc));
    schema.root = original.clone();
    schema.root["properties"]["schema"]["const"] = json!("wrong");
    assert!(!schema.accepts(doc));
    schema.root = original.clone();
    let status = &doc["link"][0]["status"];
    schema.root["properties"]["link"]["items"]["properties"]["status"]["enum"]
        .as_array_mut()
        .unwrap()
        .retain(|s| s != status);
    assert!(!schema.accepts(doc));
    schema.root = original;
}

#[test]
fn links_documents() {
    for (rpc, name, folder) in [
        (false, "veryn.links/0", "links"),
        (true, "veryn.links-rpc/0", "links-rpc"),
    ] {
        let mut schema = Schema::load(name);
        source_labels(&schema.root, rpc);
        schema.check(&run(rpc, None, false));
        let unsupported = run(rpc, None, true);
        assert_eq!(unsupported["coverage"]["not_scanned"]["kotlin"], 1);
        schema.check(&unsupported);
        let mut checked = false;
        let mut seen = BTreeSet::new();
        for dir in fs::read_dir(Path::new("../../fixtures").join(folder))
            .unwrap()
            .map(Result::unwrap)
            .filter(|d| d.path().is_dir())
        {
            let doc = run(rpc, Some(&dir.path()), false);
            schema.check(&doc);
            if !checked && doc["link"][0].is_object() {
                controls(&mut schema, &doc);
                checked = true;
            }
            for (key, rows) in doc.as_object().unwrap() {
                for (i, row) in rows.as_array().into_iter().flatten().enumerate() {
                    if let Some(cause) = row.get("cause") {
                        let empty = cause == "";
                        if seen.insert((key.clone(), empty)) {
                            let mut changed = doc.clone();
                            changed[key][i]["status"] =
                                json!(if empty { "unknown" } else { "static" });
                            assert!(!schema.accepts(&changed));
                        }
                    }
                }
            }
        }
        assert!(checked);
        assert_eq!(seen.len(), if rpc { 8 } else { 4 });
        schema.summary();
    }
}

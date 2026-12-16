//! The closed subset used by the bundled schemas, not a general JSON Schema reader.
use serde_json::{Value, json};
use std::{collections::BTreeSet, fs, io::Write, path::Path};

type Check = Result<(), String>;
const DRAFT: &str = "https://json-schema.org/draft/2020-12/schema";

fn reference<'a>(root: &'a Value, name: &str) -> Result<&'a Value, String> {
    name.strip_prefix("#/$defs/")
        .and_then(|key| root["$defs"].get(key))
        .ok_or_else(|| format!("unknown reference {name}"))
}

// Inspect even unused definitions and alternatives before looking at any examples.
fn inspect(root: &Value, node: &Value) -> Check {
    let fields = node.as_object().ok_or("expected a schema object")?;
    for (key, value) in fields {
        match key.as_str() {
            "$schema" if value == DRAFT => (),
            "description" if value.as_str().is_some_and(|s| !s.trim().is_empty()) => (),
            "$ref" => {
                reference(root, value.as_str().ok_or("invalid reference")?)?;
            }
            "type"
                if matches!(
                    value.as_str(),
                    Some("object" | "array" | "string" | "integer" | "boolean" | "null")
                ) => {}
            "$defs" | "properties" => {
                for (name, child) in value.as_object().ok_or("expected schema map")? {
                    if key == "properties" && child.get("description").is_none() {
                        return Err(format!("no description for {name}"));
                    }
                    inspect(root, child).map_err(|e| format!("{name}: {e}"))?;
                }
            }
            "required" => {
                let names = value.as_array().ok_or("invalid required")?;
                let mut unique = BTreeSet::new();
                for name in names {
                    let k = name.as_str().ok_or("invalid required name")?;
                    if !unique.insert(k) || node["properties"].get(k).is_none() {
                        return Err(format!("invalid required property {k}"));
                    }
                }
            }
            "additionalProperties" if value == false => (),
            "additionalProperties" | "items" => inspect(root, value)?,
            "oneOf" => {
                for branch in value
                    .as_array()
                    .filter(|a| !a.is_empty())
                    .ok_or("invalid oneOf")?
                {
                    inspect(root, branch)?;
                }
            }
            "enum"
                if value.as_array().is_some_and(|a| {
                    !a.is_empty() && a.iter().enumerate().all(|(i, v)| !a[..i].contains(v))
                }) => {}
            "const" => (),
            "minimum" if value.is_u64() => (),
            _ => return Err(format!("unknown keyword or invalid value: {key}")),
        }
    }
    if node["type"] == "object"
        && !(node["properties"].is_object()
            && node["required"].is_array()
            && (node["additionalProperties"] == false
                || (node["properties"].as_object().unwrap().is_empty()
                    && node["additionalProperties"].is_object())))
    {
        return Err("expected a closed record or typed map".into());
    }
    Ok(())
}

fn validate(root: &Value, node: &Value, v: &Value, depth: usize) -> Check {
    if depth > 96 {
        return Err("reference depth exceeded".into());
    }
    let check = |s: &Value, value: &Value| validate(root, s, value, depth + 1);
    if let Some(name) = node["$ref"].as_str() {
        check(reference(root, name)?, v)?;
    }
    if let Some(t) = node["type"].as_str() {
        let ok = match t {
            "object" => v.is_object(),
            "array" => v.is_array(),
            "string" => v.is_string(),
            "integer" => v.is_u64() || v.is_i64() || v.as_f64().is_some_and(|x| x.fract() == 0.0),
            "boolean" => v.is_boolean(),
            "null" => v.is_null(),
            _ => false,
        };
        if !ok {
            return Err(format!("expected {t}"));
        }
    }
    if node.get("const").is_some_and(|c| c != v) {
        return Err(format!("expected {}", node["const"]));
    }
    if node["enum"]
        .as_array()
        .is_some_and(|values| !values.contains(v))
    {
        return Err(format!("not in enum: {v}"));
    }
    if let (Some(n), Some(min)) = (v.as_f64(), node["minimum"].as_f64())
        && n < min
    {
        return Err(format!("{n} below minimum {min}"));
    }
    if let Some(branches) = node["oneOf"].as_array() {
        let errors: Vec<_> = branches.iter().filter_map(|s| check(s, v).err()).collect();
        if branches.len() - errors.len() != 1 {
            return Err(format!("oneOf: {errors:?}"));
        }
    }
    if let Some(obj) = v.as_object() {
        for name in node["required"].as_array().into_iter().flatten() {
            if !obj.contains_key(name.as_str().unwrap()) {
                return Err(format!("missing {name}"));
            }
        }
        for (key, value) in obj {
            if let Some(schema) = node["properties"]
                .get(key)
                .or_else(|| node.get("additionalProperties"))
            {
                if schema == false {
                    return Err(format!("unexpected {key}"));
                }
                check(schema, value).map_err(|e| format!("{key}: {e}"))?;
            }
        }
    }
    if let (Some(array), Some(items)) = (v.as_array(), node.get("items")) {
        for (i, item) in array.iter().enumerate() {
            check(items, item).map_err(|e| format!("[{i}]: {e}"))?;
        }
    }
    Ok(())
}

pub struct Schema {
    pub root: Value,
    unseen: BTreeSet<String>,
    tested: BTreeSet<String>,
}

impl Schema {
    pub fn load(name: &str) -> Self {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../docs/schemas")
            .join(format!("{}.schema.json", name.replace('/', "-")));
        let root: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(root["$schema"], DRAFT);
        assert_eq!(root["properties"]["schema"]["const"], name);
        inspect(&root, &root).unwrap();
        let mut unseen = BTreeSet::new();
        inventory(&root, "$", &mut unseen);
        Self {
            root,
            unseen,
            tested: BTreeSet::new(),
        }
    }

    pub fn check(&mut self, doc: &Value) {
        validate(&self.root, &self.root, doc, 0).unwrap();
        probe(
            &self.root,
            &self.root,
            doc,
            "$",
            &mut self.unseen,
            &mut self.tested,
        );
    }

    pub fn accepts(&self, doc: &Value) -> bool {
        inspect(&self.root, &self.root).is_ok() && validate(&self.root, &self.root, doc, 0).is_ok()
    }

    pub fn summary(&self) {
        writeln!(
            std::io::stderr().lock(),
            "{}: {} tested records; unseen: {}",
            self.root["properties"]["schema"]["const"],
            self.tested.len(),
            self.unseen.iter().cloned().collect::<Vec<_>>().join(" ")
        )
        .unwrap();
    }
}

fn inventory(node: &Value, path: &str, unseen: &mut BTreeSet<String>) {
    for key in ["$defs", "properties"] {
        if let Some(fields) = node[key].as_object() {
            for (k, child) in fields {
                let p = if key == "$defs" {
                    k.clone()
                } else {
                    format!("{path}.{k}")
                };
                if key == "properties" {
                    unseen.insert(p.clone());
                }
                inventory(child, &p, unseen);
            }
        }
    }
    for key in ["items", "additionalProperties"] {
        if let Some(child) = node.get(key).filter(|s| s.is_object()) {
            inventory(child, path, unseen);
        }
    }
    for (i, branch) in node["oneOf"].as_array().into_iter().flatten().enumerate() {
        inventory(branch, &format!("{path}/{i}"), unseen);
    }
    for value in node["enum"].as_array().into_iter().flatten() {
        unseen.insert(format!("{path}={value}"));
    }
}

// Mutate each distinct record at its own schema boundary, using the real subtree.
fn probe(
    root: &Value,
    node: &Value,
    v: &Value,
    path: &str,
    unseen: &mut BTreeSet<String>,
    tested: &mut BTreeSet<String>,
) {
    if let Some(name) = node["$ref"].as_str() {
        probe(
            root,
            reference(root, name).unwrap(),
            v,
            &name[8..],
            unseen,
            tested,
        );
    }
    for (i, branch) in node["oneOf"].as_array().into_iter().flatten().enumerate() {
        if validate(root, branch, v, 0).is_ok() {
            probe(root, branch, v, &format!("{path}/{i}"), unseen, tested);
        }
    }
    if node.get("enum").is_some() {
        unseen.remove(&format!("{path}={v}"));
    }
    if let (Some(items), Some(values)) = (node.get("items"), v.as_array()) {
        for item in values {
            probe(root, items, item, path, unseen, tested);
        }
    }
    if node["type"] != "object" {
        return;
    }
    if tested.insert(path.to_owned()) {
        let mut changed = v.clone();
        for name in node["required"].as_array().unwrap() {
            let key = name.as_str().unwrap();
            let saved = changed.as_object_mut().unwrap().remove(key).unwrap();
            assert!(validate(root, node, &changed, 0).is_err(), "{path}.{key}");
            changed[key] = saved;
        }
        changed["__invented"] = Value::Null;
        assert!(
            validate(root, node, &changed, 0).is_err(),
            "{path}: unexpected field or wrong map value"
        );
    }
    for (key, value) in v.as_object().unwrap() {
        if let Some(child) = node["properties"].get(key) {
            let p = format!("{path}.{key}");
            unseen.remove(&p);
            probe(root, child, value, &p, unseen, tested);
        } else {
            probe(
                root,
                &node["additionalProperties"],
                value,
                path,
                unseen,
                tested,
            );
        }
    }
}

#[test]
fn keyword_controls() {
    for (s, yes, no) in [
        (json!({"type":"integer"}), json!(2.0), json!(1.5)),
        (json!({"minimum":1}), json!(1), json!(0)),
        (json!({"enum":["a","b"]}), json!("a"), json!("c")),
        (json!({"const":false}), json!(false), json!(true)),
        (
            json!({"items":{"type":"string"}}),
            json!(["a"]),
            json!(["a", 1]),
        ),
        (
            json!({"oneOf":[{"type":"string"},{"const":"x"}]}),
            json!("a"),
            json!("x"),
        ),
        (
            json!({"$defs":{"n":{"type":"null"}},"$ref":"#/$defs/n"}),
            Value::Null,
            json!(false),
        ),
        (
            json!({"properties":{"a":{"description":"A flag.","type":"boolean"}}}),
            json!({"a":true}),
            json!({"a":1}),
        ),
        (
            json!({"required":["a"],"properties":{"a":{"description":"A value."}}}),
            json!({"a":1}),
            json!({}),
        ),
        (
            json!({"additionalProperties":false}),
            json!({}),
            json!({"x":0}),
        ),
        (
            json!({"additionalProperties":{"type":"integer"}}),
            json!({"a":1}),
            json!({"a":"one"}),
        ),
    ] {
        inspect(&s, &s).unwrap();
        validate(&s, &s, &yes, 0).unwrap();
        assert!(validate(&s, &s, &no, 0).is_err(), "{s}");
    }
    for s in [
        json!({"$defs":{"unused":{"typo":1}}}),
        json!({"$ref":"https://example.invalid"}),
        json!({"$schema":"other"}),
        json!({"description":1}),
        json!({"additionalProperties":true}),
    ] {
        assert!(inspect(&s, &s).is_err());
    }
}

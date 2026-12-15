use std::collections::BTreeMap;
use veryn_lang::universal::{PARSER_VERSION, REGISTRY};

const ROOT: &str = include_str!("../../../Cargo.toml");
const LANG: &str = include_str!("../Cargo.toml");

type Releases<'a> = BTreeMap<&'a str, &'a str>;

fn releases() -> Releases<'static> {
    let mut versions: Releases = REGISTRY.iter().map(|g| (g.id(), g.version())).collect();
    assert_eq!(versions.len(), REGISTRY.len());
    assert_eq!(versions.len(), 19);
    assert!(versions.insert("parser", PARSER_VERSION).is_none());
    versions
}

// Only the manifests' single-line pins and dotted workspace flags.
fn check(text: &str, inherited: bool, versions: &Releases<'_>) -> Result<(), String> {
    let table = if inherited {
        "[dependencies]"
    } else {
        "[workspace.dependencies]"
    };
    let mut active = false;
    let mut entries = BTreeMap::new();
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or_default().trim();
        if line.starts_with('[') {
            active = line == table;
        } else if active && line.starts_with("tree-sitter") {
            let (key, value) = line
                .split_once('=')
                .ok_or_else(|| format!("invalid {line}"))?;
            let mut name = key.trim();
            if inherited {
                name = name
                    .strip_suffix(".workspace")
                    .ok_or_else(|| format!("not inherited {name}"))?;
                if value.trim() != "true" {
                    return Err(format!("not inherited {name}"));
                }
            }
            if entries.insert(name, value.trim()).is_some() {
                return Err(format!("duplicate {name}"));
            }
        }
    }

    let mut packages = std::collections::BTreeSet::new();
    for (&id, version) in versions {
        let name = match id {
            "parser" => "tree-sitter".to_owned(),
            "csharp" => "tree-sitter-c-sharp".to_owned(),
            "kotlin" => "tree-sitter-kotlin-ng".to_owned(),
            "tsx" => "tree-sitter-typescript".to_owned(),
            other => format!("tree-sitter-{other}"),
        };
        let actual = entries
            .get(name.as_str())
            .ok_or_else(|| format!("missing {name}"))?;
        if !inherited && **actual != format!("\"={version}\"") {
            return Err(format!("expected exact {id} {version}, found {actual}"));
        }
        packages.insert(name);
    }
    assert_eq!(packages.len(), 19);
    if let Some(name) = entries.keys().find(|key| !packages.contains(**key)) {
        return Err(format!("unknown {name}"));
    }
    Ok(())
}

#[test]
fn registry_releases_match_workspace() {
    assert_eq!(check(ROOT, false, &releases()), Ok(()));
}

#[test]
fn registry_packages_are_inherited() {
    assert_eq!(check(LANG, true, &releases()), Ok(()));
}

#[test]
fn registry_pins_reject_drift() {
    let versions = releases();
    for id in ["parser", "rust", "tsx", "typescript"] {
        let mut changed = versions.clone();
        let other = format!("{}0", versions[id]);
        changed.insert(id, &other);
        let error = check(ROOT, false, &changed).unwrap_err();
        assert!(
            error.starts_with(&format!("expected exact {id} ")),
            "{error}"
        );
    }

    fn entry<'a>(text: &'a str, key: &str) -> &'a str {
        text.lines()
            .find(|line| {
                line.split_once('=')
                    .is_some_and(|(name, _)| name.trim() == key)
            })
            .unwrap()
    }
    let pin = entry(ROOT, "tree-sitter-go");
    let changed =
        |replacement: &str| check(&ROOT.replace(pin, replacement), false, &versions).unwrap_err();
    assert!(changed(&pin.replace("\"=", "\"")).starts_with("expected exact go "));
    assert_eq!(changed(&format!("# {pin}")), "missing tree-sitter-go");
    assert_eq!(
        changed(&format!("{pin}\n{pin}")),
        "duplicate tree-sitter-go"
    );
    let unknown = pin.replace("tree-sitter-go", "tree-sitter-extra");
    assert_eq!(
        changed(&format!("{pin}\n{unknown}")),
        "unknown tree-sitter-extra"
    );
    let moved = format!("{}\n[other]\n{pin}", ROOT.replace(pin, ""));
    assert_eq!(
        check(&moved, false, &versions).unwrap_err(),
        "missing tree-sitter-go"
    );

    let flag = entry(LANG, "tree-sitter-go.workspace");
    let local = LANG.replace(flag, &flag.replace("true", "false"));
    assert_eq!(
        check(&local, true, &versions).unwrap_err(),
        "not inherited tree-sitter-go"
    );
}

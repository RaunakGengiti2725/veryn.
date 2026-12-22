//! Where a crate name leads, by the `Cargo.toml` files of the project.

use super::{
    super::manifest::{Manifest, split, string},
    join, parent, walk,
};
use std::collections::{BTreeMap, BTreeSet};

/// Where the manifests say that a dependency comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Origin {
    /// No package of the project has its name.
    Outside,
    /// A `path` leads to this folder.
    Folder(String),
    /// Taken by version or from a repository, but the project holds a package
    /// of that name. A patch, or the published version, can be meant.
    Unclear,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Package {
    pub dir: String,
    /// The name of the library in Rust code.
    pub library: String,
    pub lib_root: Option<String>,
    pub roots: Vec<String>,
    /// By the name in Rust code.
    pub dependencies: BTreeMap<String, Origin>,
}

/// Each dependency with its fields. A plain version has none.
fn declared(manifest: &Manifest, workspace: bool) -> BTreeMap<String, BTreeMap<String, String>> {
    let mut out: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    for (section, key, value) in &manifest.entries {
        let inherited = section.starts_with("workspace.");
        if inherited != workspace {
            continue;
        }
        let Some((_, tail)) = section
            .rsplit_once("dependencies")
            .filter(|(head, _)| head.is_empty() || head.ends_with(['.', '-']))
        else {
            continue;
        };
        if let Some(name) = tail.strip_prefix('.') {
            // [dependencies.name]
            out.entry(name.to_owned())
                .or_default()
                .insert(key.clone(), value.clone());
        } else if let Some((name, field)) = key.split_once('.') {
            // name.workspace = true
            out.entry(name.to_owned())
                .or_default()
                .insert(field.to_owned(), value.clone());
        } else {
            let fields = out.entry(key.clone()).or_default();
            if let Some(table) = value.strip_prefix('{').and_then(|v| v.strip_suffix('}')) {
                for pair in split(table) {
                    if let Some((k, v)) = pair.split_once('=') {
                        fields.insert(k.trim().to_owned(), v.trim().to_owned());
                    }
                }
            }
        }
    }
    out
}

pub(super) fn packages<'a>(
    manifests: impl IntoIterator<Item = (&'a str, &'a str)>,
    files: &BTreeSet<&str>,
) -> Vec<Package> {
    let manifests: BTreeMap<String, Manifest> = manifests
        .into_iter()
        .filter(|(path, _)| path.rsplit('/').next() == Some("Cargo.toml"))
        .map(|(path, source)| (parent(path).to_owned(), Manifest::read(source)))
        .collect();
    let names: BTreeSet<String> = manifests
        .values()
        .filter_map(|m| m.get("package", "name"))
        .map(|name| name.replace('-', "_"))
        .collect();
    let mut out = Vec::new();
    for (dir, manifest) in &manifests {
        let Some(name) = manifest.get("package", "name") else {
            continue;
        };
        let library = manifest
            .get("lib", "name")
            .unwrap_or(name)
            .replace('-', "_");
        let lib_root = manifest
            .get("lib", "path")
            .map_or_else(|| Some(join(dir, "src/lib.rs")), |p| walk(dir, &p))
            .filter(|p| files.contains(p.as_str()));
        let mut roots: Vec<String> = lib_root.iter().cloned().collect();
        for (section, key, value) in &manifest.entries {
            let target = matches!(section.as_str(), "bin" | "test" | "bench" | "example")
                && key == "path"
                || section == "package" && key == "build";
            if target && let Some(path) = string(value).and_then(|p| walk(dir, &p)) {
                roots.push(path);
            }
        }
        roots.extend(["src/main.rs", "build.rs"].map(|p| join(dir, p)));
        for folder in ["src/bin", "tests", "benches", "examples"] {
            let folder = join(dir, folder) + "/";
            for file in files.range(folder.as_str()..) {
                let Some(below) = file.strip_prefix(&folder) else {
                    break;
                };
                // `tests/a.rs` and `tests/a/main.rs`
                if !below
                    .strip_suffix("/main.rs")
                    .unwrap_or(below)
                    .contains('/')
                {
                    roots.push((*file).to_owned());
                }
            }
        }
        roots.sort();
        roots.dedup();
        out.push(Package {
            dir: dir.clone(),
            library,
            lib_root,
            roots,
            dependencies: dependencies(dir, manifest, &manifests, &names),
        });
    }
    out
}

fn dependencies(
    dir: &str,
    manifest: &Manifest,
    all: &BTreeMap<String, Manifest>,
    names: &BTreeSet<String>,
) -> BTreeMap<String, Origin> {
    // The nearest manifest above with a workspace.
    let mut at = Some(dir);
    let mut workspace = None;
    while let Some(d) = at {
        if let Some(m) = all.get(d)
            && m.entries.iter().any(|(s, _, _)| s.starts_with("workspace"))
        {
            workspace = Some((d, declared(m, true)));
            break;
        }
        at = (!d.is_empty()).then(|| parent(d));
    }
    let mut out = BTreeMap::new();
    for (name, fields) in declared(manifest, false) {
        let mut base = dir;
        let mut from = &fields;
        if fields.get("workspace").is_some_and(|v| v == "true") {
            let shared = workspace
                .as_ref()
                .and_then(|(d, w)| Some((d, w.get(&name)?)));
            // Without the workspace the place of the crate is not known.
            let Some((d, shared)) = shared else { continue };
            base = d;
            from = shared;
        }
        let name = name.replace('-', "_");
        // A path or a name that cannot be read leaves the entry out.
        let origin = if let Some(path) = from.get("path") {
            let Some(folder) = string(path).and_then(|p| walk(base, &p)) else {
                continue;
            };
            Origin::Folder(folder)
        } else {
            let package = match from.get("package") {
                None => name.clone(),
                Some(package) => match string(package) {
                    Some(package) => package.replace('-', "_"),
                    None => continue,
                },
            };
            if names.contains(&package) {
                Origin::Unclear
            } else {
                Origin::Outside
            }
        };
        out.insert(name, origin);
    }
    out
}

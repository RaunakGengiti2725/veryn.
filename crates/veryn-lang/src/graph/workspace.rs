//! Imports of a package of the project by its name.
//!
//! A package manager decides where such a name leads, and its result is not in the
//! source. So a file is named only if the manifests leave one answer. Everything else
//! stays open, and an open request is reported as unknown, never as external.

use super::config::{Json, ancestors, join, package, parent};
use std::collections::BTreeMap;

const LISTS: [&str; 4] = [
    "dependencies",
    "devDependencies",
    "peerDependencies",
    "optionalDependencies",
];
/// The fields that can name the file of a package without a subpath.
const ENTRIES: [&str; 4] = ["main", "module", "types", "typings"];
/// Fields that send some tools to other files, in ways that are not read here.
const REMAPS: [&str; 2] = ["browser", "typesVersions"];

/// How a path has to be answered by the files of the project.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Need {
    /// The full name of a file that is there.
    Exact,
    /// A path that the resolver completes to a file that is there.
    Probed,
    /// If the resolver finds a file for it, it has to be the same one.
    Agrees,
}

pub(super) enum Place {
    /// Not a package of the project.
    Elsewhere,
    /// A package of the project, but which file is meant is not settled.
    Open,
    /// All of these have to lead to one file in the directory of the package.
    Paths {
        dir: String,
        paths: Vec<(Need, String)>,
    },
}

#[derive(Default)]
pub(super) struct Workspace {
    /// Directory to its manifest, None if it cannot be read.
    manifests: BTreeMap<String, Option<Json>>,
    /// Name to the directories of all packages that have it.
    owners: BTreeMap<String, Vec<String>>,
    /// The keys of every override, which can name more than the package.
    overrides: Vec<String>,
}

impl Workspace {
    pub(super) fn add(&mut self, dir: String, manifest: Option<Json>) {
        let name = manifest.as_ref().and_then(|m| m.get("name")?.text());
        if let Some(name) = name {
            let owners = self.owners.entry(name.to_owned()).or_default();
            owners.push(dir.clone());
        }
        if let Some(manifest) = &manifest {
            overrides(manifest, &mut self.overrides);
        }
        self.manifests.insert(dir, manifest);
    }

    pub(super) fn has(&self, name: &str) -> bool {
        self.owners.contains_key(name)
    }

    /// The directory of the only package with this name.
    pub(super) fn home(&self, name: &str) -> Option<&str> {
        match self.owners.get(name)?.as_slice() {
            [dir] => Some(dir),
            _ => None,
        }
    }

    pub(super) fn place(&self, importer: &str, spec: &str) -> Place {
        let name = package(spec);
        if !self.has(name) {
            return Place::Elsewhere;
        }
        let found = self.home(name).and_then(|dir| {
            let own = self.manifests.get(dir)?.as_ref()?;
            let linked = !below(importer, dir) && self.linked(importer, name, dir);
            let paths = linked.then(|| self.paths(dir, own, &spec[name.len()..]))??;
            Some(Place::Paths {
                dir: dir.to_owned(),
                paths,
            })
        });
        found.unwrap_or(Place::Open)
    }

    /// Whether the nearest manifest that declares the name takes it from this directory.
    fn linked(&self, importer: &str, name: &str, home: &str) -> bool {
        // An override can send the name to another package, wherever it is declared.
        if self.overrides.iter().any(|key| key.contains(name)) {
            return false;
        }
        for dir in ancestors(importer) {
            let manifest = match self.manifests.get(dir) {
                None => continue,
                // What it declares is not known.
                Some(None) => return false,
                Some(Some(manifest)) => manifest,
            };
            let lists = LISTS.iter().filter_map(|list| manifest.get(list));
            let mut versions = lists.filter_map(|list| list.get(name)).map(Json::text);
            let Some(first) = versions.next() else {
                continue;
            };
            return match first {
                Some(version) if versions.all(|other| other == first) => {
                    self.leads(version.trim(), dir, home)
                }
                _ => false,
            };
        }
        false
    }

    /// Whether a version, declared in `from`, can only mean the package in `home`.
    fn leads(&self, version: &str, from: &str, home: &str) -> bool {
        if version == "*" {
            return self.member(from, home);
        }
        if let Some(range) = version.strip_prefix("workspace:") {
            // Another name or a path is not a range.
            return !range.is_empty()
                && range.starts_with(|c: char| c.is_ascii_digit() || "*^~<>=".contains(c))
                && range
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "*^~<>=.-+ |".contains(c));
        }
        ["file:", "link:", "portal:"]
            .iter()
            .find_map(|scheme| version.strip_prefix(scheme))
            .is_some_and(|path| {
                !path.is_empty()
                    && !path.starts_with('~')
                    && join(from, path).as_deref() == Some(home)
            })
    }

    /// Whether the nearest workspace around both directories lists the package.
    fn member(&self, from: &str, home: &str) -> bool {
        let around =
            std::iter::successors(Some(from), |dir| (!dir.is_empty()).then(|| parent(dir)));
        for root in around.filter(|root| below(home, root)) {
            let manifest = match self.manifests.get(root) {
                None => continue,
                Some(None) => return false,
                Some(Some(manifest)) => manifest,
            };
            let Some(mut list) = manifest.get("workspaces") else {
                continue;
            };
            if let Some(packages) = list.get("packages") {
                list = packages;
            }
            let Json::List(patterns) = list else {
                return false;
            };
            let listed: Option<Vec<bool>> = patterns
                .iter()
                .map(|pattern| lists(root, pattern.text()?, home))
                .collect();
            return listed.is_some_and(|listed| listed.contains(&true));
        }
        false
    }

    /// The paths that a request can mean in a package. `rest` is empty or starts with a
    /// slash.
    fn paths(&self, dir: &str, own: &Json, rest: &str) -> Option<Vec<(Need, String)>> {
        if REMAPS.iter().any(|field| own.get(field).is_some()) {
            return None;
        }
        let plain = |part: &str| !matches!(part, "" | "." | ".." | "node_modules");
        let subpath = rest.strip_prefix('/');
        if subpath.is_some_and(|p| p.contains('*') || !p.split('/').all(plain)) {
            return None;
        }
        let entries: Vec<String> = ENTRIES
            .iter()
            .filter_map(|field| own.get(field))
            .map(|entry| inside(dir, entry.text()?))
            .collect::<Option<_>>()?;
        let mut paths = Vec::new();
        if let Some(exports) = own.get("exports") {
            let wanted = format!(".{rest}");
            let (target, middle) = exported(exports, &wanted)?;
            leaves(target, middle, dir, &mut paths)?;
            // An older resolution does not know `exports`.
            match subpath {
                None => paths.extend(entries.into_iter().map(|path| (Need::Agrees, path))),
                Some(subpath) => paths.push((Need::Agrees, inside(dir, subpath)?)),
            }
        } else if let Some(subpath) = subpath {
            paths.push((Need::Probed, inside(dir, subpath)?));
        } else if entries.is_empty() {
            paths.push((Need::Probed, inside(dir, "index")?));
        } else {
            paths.extend(entries.into_iter().map(|path| (Need::Probed, path)));
        }
        // A directory with its own manifest has its own entry.
        let nested = |path: &str| path != dir && self.manifests.contains_key(path);
        (!paths.iter().any(|(_, path)| nested(path))).then_some(paths)
    }
}

/// Whether a path is a directory or something in it.
pub(super) fn below(path: &str, dir: &str) -> bool {
    dir.is_empty()
        || path
            .strip_prefix(dir)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// A path of a manifest that stays in the directory of the package.
fn inside(dir: &str, path: &str) -> Option<String> {
    join(dir, path).filter(|path| below(path, dir))
}

/// The names that a manifest replaces for the whole tree.
fn overrides(manifest: &Json, out: &mut Vec<String>) {
    fn keys(replaced: &Json, out: &mut Vec<String>) {
        for (key, value) in replaced.fields() {
            out.push(key.clone());
            keys(value, out);
        }
    }
    let pnpm = manifest.get("pnpm").and_then(|pnpm| pnpm.get("overrides"));
    let all = [manifest.get("overrides"), manifest.get("resolutions"), pnpm];
    for replaced in all.into_iter().flatten() {
        keys(replaced, out);
    }
}

/// Whether a pattern of `workspaces` lists the directory. None for a form that is not
/// read here.
fn lists(root: &str, pattern: &str, home: &str) -> Option<bool> {
    let (dir, star) = match pattern.strip_suffix("/*") {
        Some(dir) => (dir, true),
        None => (pattern, false),
    };
    if dir.is_empty() || dir.contains(['*', '!', '?', '{', '}', '[', ']', '(', ')']) {
        return None;
    }
    let dir = join(root, dir)?;
    let listed = if star { parent(home) } else { home };
    Some(!home.is_empty() && dir == listed)
}

/// The target of a request in `exports`, and what its star stands for.
fn exported<'j, 's>(exports: &'j Json, request: &'s str) -> Option<(&'j Json, &'s str)> {
    let fields = exports.fields();
    let paths = fields.iter().filter(|(key, _)| key.starts_with('.'));
    match paths.count() {
        0 => return (request == ".").then_some((exports, "")),
        count if count != fields.len() => return None,
        _ => {}
    }
    if let Some(target) = exports.get(request) {
        return Some((target, ""));
    }
    fields
        .iter()
        .filter_map(|(key, target)| {
            let (before, after) = key.split_once('*')?;
            let middle = request.strip_prefix(before)?.strip_suffix(after)?;
            (!middle.is_empty()).then_some(((before.len(), key.len()), target, middle))
        })
        .max_by_key(|(length, _, _)| *length)
        .map(|(_, target, middle)| (target, middle))
}

/// Every file that a target names under any condition. None if one of them is not a
/// path in the package.
fn leaves(target: &Json, middle: &str, dir: &str, out: &mut Vec<(Need, String)>) -> Option<()> {
    match target {
        Json::Text(path) => {
            let stars = usize::from(!middle.is_empty());
            let path = path.strip_prefix("./")?;
            if path.matches('*').count() != stars {
                return None;
            }
            out.push((Need::Exact, inside(dir, &path.replace('*', middle))?));
            Some(())
        }
        Json::Object(fields) if !fields.is_empty() => fields
            .iter()
            .try_for_each(|(_, target)| leaves(target, middle, dir, out)),
        _ => None,
    }
}

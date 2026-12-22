//! Path aliases and declared packages, read from `tsconfig.json` and `package.json`.
//!
//! An alias only proposes paths. The resolver still has to find a file at one of them.

use super::{
    Tree,
    workspace::{Place, Workspace},
};
use oxc_allocator::Allocator;
use oxc_ast::ast::{Expression, ObjectPropertyKind, Statement};
use oxc_parser::Parser;
use oxc_span::SourceType;
use std::collections::{BTreeMap, BTreeSet};
use veryn_core::id::RepoPath;

const MAX_BYTES: usize = 1024 * 1024;
/// Configuration is read on the thread of the caller, so its nesting stays small.
const MAX_NESTING: usize = 64;
const MAX_EXTENDS: usize = 16;
/// How the version of a dependency can start when it comes from outside the project.
const REMOTE: [&str; 14] = [
    "bitbucket",
    "catalog",
    "gist",
    "git",
    "git+http",
    "git+https",
    "git+ssh",
    "github",
    "gitlab",
    "http",
    "https",
    "jsr",
    "npm",
    "ssh",
];

pub(super) enum Json {
    Text(String),
    List(Vec<Json>),
    Object(Vec<(String, Json)>),
    Other,
}

impl Json {
    /// Accepts the comments and trailing commas that TypeScript allows.
    fn parse(bytes: &[u8]) -> Option<Self> {
        if bytes.len() > MAX_BYTES {
            return None;
        }
        if !plain(bytes) {
            return None;
        }
        let text = std::str::from_utf8(bytes).ok()?;
        let text = format!("({}\n)", text.strip_prefix('\u{feff}').unwrap_or(text));
        let arena = Allocator::default();
        let parsed = Parser::new(&arena, &text, SourceType::cjs()).parse();
        if parsed.fatal_error || !parsed.diagnostics.is_empty() {
            return None;
        }
        match parsed.program.body.as_slice() {
            [Statement::ExpressionStatement(only)] => {
                Some(Self::of(only.expression.get_inner_expression()))
            }
            _ => None,
        }
    }

    fn of(value: &Expression<'_>) -> Self {
        match value {
            Expression::StringLiteral(text) => text
                .value
                .as_str()
                .map_or(Self::Other, |text| Self::Text(text.to_owned())),
            Expression::ArrayExpression(list) => Self::List(
                list.elements
                    .iter()
                    .map(|e| e.as_expression().map_or(Self::Other, Self::of))
                    .collect(),
            ),
            Expression::ObjectExpression(object) => Self::Object(
                object
                    .properties
                    .iter()
                    .filter_map(|property| match property {
                        ObjectPropertyKind::ObjectProperty(p) => Some((
                            p.key.static_name()?.as_str()?.to_owned(),
                            Self::of(&p.value),
                        )),
                        ObjectPropertyKind::MethodProperty(_)
                        | ObjectPropertyKind::SpreadProperty(_) => None,
                    })
                    .collect(),
            ),
            _ => Self::Other,
        }
    }

    pub(super) fn get(&self, key: &str) -> Option<&Self> {
        match self {
            // The last one of repeated keys wins.
            Self::Object(fields) => fields.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub(super) fn fields(&self) -> &[(String, Self)] {
        match self {
            Self::Object(fields) => fields,
            _ => &[],
        }
    }

    pub(super) fn text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text),
            _ => None,
        }
    }
}

/// Whether the text has only the tokens of JSON with comments, nested at most
/// [`MAX_NESTING`] deep. The parser is recursive and accepts every expression, and an
/// overflow of the stack cannot be caught, so nothing else may reach it.
fn plain(bytes: &[u8]) -> bool {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let mut depth = 0usize;
    let mut i = 0;
    while let Some(&byte) = bytes.get(i) {
        i += 1;
        match byte {
            b'"' => {
                while let Some(&byte) = bytes.get(i) {
                    if matches!(byte, b'\n' | b'\r') {
                        return false;
                    }
                    i += if byte == b'\\' { 2 } else { 1 };
                    if byte == b'"' {
                        break;
                    }
                }
            }
            b'/' => {
                let rest = &bytes[i..];
                let length = match rest.first() {
                    Some(b'/') => rest.iter().position(|&b| matches!(b, b'\n' | b'\r')),
                    Some(b'*') => rest
                        .windows(2)
                        .skip(1)
                        .position(|end| end == b"*/")
                        .map(|at| at + 3),
                    _ => return false,
                };
                let length = length.unwrap_or(rest.len());
                // These line breaks end a comment for the parser, which would read on.
                if rest[..length]
                    .windows(3)
                    .any(|b| matches!(b, b"\xe2\x80\xa8" | b"\xe2\x80\xa9"))
                {
                    return false;
                }
                i += length;
            }
            b'{' | b'[' => {
                depth += 1;
                if depth > MAX_NESTING {
                    return false;
                }
            }
            b'}' | b']' => depth = depth.saturating_sub(1),
            b':' | b',' | b'.' | b' ' | b'\t' | b'\n' | b'\r' => {}
            // The sign of a number, never a chain of operators.
            b'-' if bytes.get(i).is_some_and(u8::is_ascii_digit) => {}
            _ if byte.is_ascii_alphanumeric() => {
                let rest = &bytes[i - 1..];
                let length = rest
                    .iter()
                    .take_while(|b| b.is_ascii_alphanumeric())
                    .count();
                let word = &rest[..length];
                if !byte.is_ascii_digit() && !matches!(word, b"true" | b"false" | b"null") {
                    return false;
                }
                i += length - 1;
            }
            _ => return false,
        }
    }
    true
}

/// Appends a relative path to a directory. None if it is absolute, leaves the project or
/// contains a placeholder.
pub(super) fn join(dir: &str, path: &str) -> Option<String> {
    if path.starts_with('/') || path.contains(['\\', '$', ':', '\0']) {
        return None;
    }
    let mut parts: Vec<&str> = dir.split('/').filter(|part| !part.is_empty()).collect();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            _ => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

pub(super) fn package(spec: &str) -> &str {
    let parts = if spec.starts_with('@') { 2 } else { 1 };
    match spec.match_indices('/').nth(parts - 1) {
        Some((end, _)) => &spec[..end],
        None => spec,
    }
}

fn configuration(file: &str) -> bool {
    file == "jsconfig.json" || (file.starts_with("tsconfig") && file.ends_with(".json"))
}

/// The directory of a path and each one above it, ending with the root.
pub(super) fn ancestors(path: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(Some(parent(path)), |dir| {
        (!dir.is_empty()).then(|| parent(dir))
    })
}

pub(super) fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// A pattern with its targets.
type Pattern = (String, Vec<String>);

#[derive(Default, Clone)]
struct Options {
    base_url: Option<String>,
    /// Patterns with their targets, and the directory of the file that holds them.
    paths: Option<(String, Vec<Pattern>)>,
}

pub(super) struct Projects<'t> {
    tree: &'t Tree,
    /// Directory to the packages that its manifest declares, and whether each one comes
    /// from outside the project.
    declared: BTreeMap<String, BTreeMap<String, bool>>,
    /// The packages of the project.
    own: Workspace,
    /// Directory to the options of each configuration in it. None if one of them cannot
    /// be read completely.
    options: BTreeMap<String, Option<Vec<Options>>>,
}

impl<'t> Projects<'t> {
    pub(super) fn new(tree: &'t Tree) -> Self {
        let mut projects = Self {
            tree,
            declared: BTreeMap::new(),
            own: Workspace::default(),
            options: BTreeMap::new(),
        };
        let mut configs = BTreeMap::new();
        for (path, bytes) in tree.files() {
            let name = path.as_str();
            if name.split('/').any(|part| part == "node_modules") {
                continue;
            }
            let dir = parent(name).to_owned();
            match name.rsplit('/').next() {
                Some("package.json") => projects.manifest(dir, bytes),
                Some(file) if configuration(file) => {
                    configs.entry(dir).or_insert_with(Vec::new).push(name);
                }
                _ => {}
            }
        }
        for path in tree.skipped().keys() {
            let name = path.as_str();
            if name.rsplit('/').next() == Some("package.json")
                && !name.split('/').any(|part| part == "node_modules")
            {
                projects.own.add(parent(name).to_owned(), None);
            }
        }
        // An extended configuration can be in a package of the project, so these come last.
        projects.options = configs
            .into_iter()
            .map(|(dir, names)| {
                let options = names.iter().map(|name| projects.load(name, 0)).collect();
                (dir, options)
            })
            .collect();
        projects
    }

    fn manifest(&mut self, dir: String, bytes: &[u8]) {
        let Some(json) = Json::parse(bytes) else {
            self.own.add(dir, None);
            return;
        };
        let mut declared = BTreeMap::new();
        for (name, version) in [
            "dependencies",
            "devDependencies",
            "peerDependencies",
            "optionalDependencies",
        ]
        .iter()
        .filter_map(|key| json.get(key))
        .flat_map(Json::fields)
        {
            let remote = version.text().is_some_and(remote);
            // One local declaration is enough, whatever the other lists say.
            *declared.entry(name.clone()).or_insert(true) &= remote;
        }
        self.declared.insert(dir.clone(), declared);
        self.own.add(dir, Some(json));
    }

    fn load(&self, path: &str, depth: usize) -> Option<Options> {
        if depth > MAX_EXTENDS {
            return None;
        }
        let bytes = self.tree.files().get(&RepoPath::new(path).ok()?)?;
        let json = Json::parse(bytes)?;
        let dir = parent(path);
        let mut options = Options::default();
        let bases: Vec<&Json> = match json.get("extends") {
            None => vec![],
            Some(Json::List(list)) => list.iter().collect(),
            Some(one) => vec![one],
        };
        for base in bases {
            let base = base.text()?;
            let target = if base.starts_with('.') {
                join(dir, base)?
            } else if base.starts_with('/') {
                return None;
            } else {
                let name = package(base);
                // The text of a published configuration is not in the project.
                let home = self.own.home(name)?;
                match base[name.len()..].trim_start_matches('/') {
                    "" => join(home, "tsconfig.json")?,
                    rest => join(home, rest)?,
                }
            };
            let exists =
                |name: &str| RepoPath::new(name).is_ok_and(|p| self.tree.files().contains_key(&p));
            let target = if exists(&target) {
                target
            } else {
                format!("{target}.json")
            };
            let inherited = self.load(&target, depth + 1)?;
            options.base_url = inherited.base_url.or(options.base_url);
            options.paths = inherited.paths.or(options.paths);
        }
        if let Some(own) = json.get("compilerOptions") {
            if let Some(url) = own.get("baseUrl") {
                options.base_url = Some(join(dir, url.text()?)?);
            }
            if let Some(paths) = own.get("paths") {
                let patterns = paths
                    .fields()
                    .iter()
                    .map(|(pattern, targets)| {
                        let targets = match targets {
                            Json::List(list) => list
                                .iter()
                                .map(|t| t.text().map(str::to_owned))
                                .collect::<Option<_>>()?,
                            _ => return None,
                        };
                        Some((pattern.clone(), targets))
                    })
                    .collect::<Option<_>>()?;
                options.paths = Some((dir.to_owned(), patterns));
            }
        }
        Some(options)
    }

    /// Every path from the root that a bare request can mean. Which configuration
    /// governs a file is not decided here, so all of the nearest directory count. Empty
    /// if no alias applies, None if a configuration leaves it open.
    pub(super) fn aliases(&self, importer: &RepoPath, spec: &str) -> Option<BTreeSet<String>> {
        let mut candidates = BTreeSet::new();
        let nearest = ancestors(importer.as_str()).find_map(|dir| self.options.get(dir));
        let Some(nearest) = nearest else {
            return Some(candidates);
        };
        for options in nearest.as_ref()? {
            if let Some((dir, patterns)) = &options.paths
                && let Some((targets, middle)) = select(patterns, spec)
            {
                let origin = options.base_url.as_ref().unwrap_or(dir);
                for target in targets {
                    candidates.insert(join(origin, &target.replacen('*', middle, 1))?);
                }
            }
            if let Some(base) = &options.base_url {
                candidates.extend(join(base, spec));
            }
        }
        Some(candidates)
    }

    /// Where a request for a package of the project leads.
    pub(super) fn place(&self, importer: &RepoPath, spec: &str) -> Place {
        self.own.place(importer.as_str(), spec)
    }

    /// Whether a manifest above the importer declares the package, none of them takes it
    /// from a path or a workspace, and the project does not contain a package of that name
    /// itself.
    pub(super) fn external(&self, importer: &RepoPath, spec: &str) -> bool {
        let name = package(spec);
        if self.own.has(name) {
            return false;
        }
        let types = match name.strip_prefix('@') {
            Some(scoped) => format!("@types/{}", scoped.replacen('/', "__", 1)),
            None => format!("@types/{name}"),
        };
        let mut found = ancestors(importer.as_str())
            .filter_map(|dir| self.declared.get(dir))
            .flat_map(|declared| [declared.get(name), declared.get(&types)])
            .flatten()
            .peekable();
        found.peek().is_some() && found.all(|remote| *remote)
    }
}

/// Whether the version of a dependency names a source outside the project. A path, a
/// workspace and every form that is not known here can lead to a file of the project.
fn remote(version: &str) -> bool {
    let version = version.trim();
    match version.split_once(':') {
        Some((scheme, _)) => REMOTE.contains(&scheme),
        None => !version.starts_with(['.', '/', '\\']) && !version.starts_with("~/"),
    }
}

/// An exact pattern wins, then the one with the longest text before its star.
fn select<'p, 's>(patterns: &'p [Pattern], spec: &'s str) -> Option<(&'p [String], &'s str)> {
    if let Some((_, targets)) = patterns.iter().rev().find(|(pattern, _)| pattern == spec) {
        return Some((targets, ""));
    }
    patterns
        .iter()
        .filter_map(|(pattern, targets)| {
            let (before, after) = pattern.split_once('*')?;
            let middle = spec.strip_prefix(before)?.strip_suffix(after)?;
            Some((before.len(), targets.as_slice(), middle))
        })
        .max_by_key(|(length, _, _)| *length)
        .map(|(_, targets, middle)| (targets, middle))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_json_reaches_the_parser() {
        for text in [
            "{\"a\": [1, -2.5e3, true, null, \"\\\" ( ! \"],}",
            "\u{feff}{ // note ( !\n \"a\": 1, /* ( ! */ /**/ \"b\": 2 }",
            "{\"@/*\": [\"./src/*\"]}",
        ] {
            assert!(plain(text.as_bytes()), "{text}");
            assert!(Json::parse(text.as_bytes()).is_some(), "{text}");
        }
        let deep = |text: &str| text.repeat(100_000);
        for text in [
            deep("!"),
            deep("- "),
            deep("("),
            deep("["),
            deep("a?b:"),
            deep("a=>"),
            deep("`${"),
            deep("<a>"),
            "f()".to_owned(),
            "/".to_owned(),
        ] {
            assert!(Json::parse(text.as_bytes()).is_none());
        }
        for text in [
            deep("new "),
            deep("typeof "),
            deep("await "),
            deep("a:"),
            deep("/*/"),
            format!("//\u{2028}{}", deep("!")),
            format!("\"\n{}", deep("!")),
        ] {
            assert!(Json::parse(text.as_bytes()).is_none());
        }
    }
}

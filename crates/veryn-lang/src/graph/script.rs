//! Imports of TypeScript and JavaScript files.
//!
//! Static imports, exports from another module, type imports, `import x = require()`,
//! `require()` and `import()` are read. Requests made through other functions, such as
//! `import.meta.glob`, `require.resolve` or a mock library, are not imports here.

use super::{
    Facts, Import, Lookup, Module, Read, Reader, Reason, Resolved, Tree, config::Projects, count,
};
use crate::{
    prescan,
    resolve::{Failure, Request, Resolver},
    universal::{self, Grammar, SourceKind},
};
use oxc_allocator::Allocator;
use oxc_ast::{
    AstKind,
    ast::{Expression, TSModuleReference},
};
use oxc_parser::Parser;
use oxc_semantic::SemanticBuilder;
use oxc_span::SourceType;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};
use veryn_core::{
    evidence::UnknownCause,
    id::RepoPath,
    snapshot::{FileEntry, Language, PolicySource, Snapshot},
};

/// Suffixes of emitted files and of the sources they come from.
const EMITTED: [(&str, &[&str]); 4] = [
    (".js", &[".ts", ".tsx"]),
    (".jsx", &[".tsx"]),
    (".mjs", &[".mts"]),
    (".cjs", &[".cts"]),
];

/// Schemes of modules that are never files of the project.
const OUTSIDE: [&str; 9] = [
    "astro",
    "bun",
    "cloudflare",
    "data",
    "http",
    "https",
    "jsr",
    "node",
    "npm",
];

/// Modules of Node that can be requested without `node:`.
const BUILTIN: [&str; 42] = [
    "assert",
    "async_hooks",
    "buffer",
    "child_process",
    "cluster",
    "console",
    "constants",
    "crypto",
    "dgram",
    "diagnostics_channel",
    "dns",
    "domain",
    "events",
    "fs",
    "http",
    "http2",
    "https",
    "inspector",
    "module",
    "net",
    "os",
    "path",
    "perf_hooks",
    "process",
    "punycode",
    "querystring",
    "readline",
    "repl",
    "stream",
    "string_decoder",
    "sys",
    "timers",
    "tls",
    "trace_events",
    "tty",
    "url",
    "util",
    "v8",
    "vm",
    "wasi",
    "worker_threads",
    "zlib",
];

pub(super) struct Script;

impl Reader for Script {
    fn grammars(&self) -> &'static [Grammar] {
        &[Grammar::Javascript, Grammar::Tsx, Grammar::Typescript]
    }

    fn read(&self, grammar: Grammar, path: &RepoPath, bytes: &[u8]) -> Result<Read, UnknownCause> {
        // JavaScript files hold JSX in practice, whatever their extension.
        let jsx = grammar != Grammar::Typescript;
        let text = prescan::check_source(bytes, jsx)?;
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let lower = path.as_str().to_ascii_lowercase();
        let ty = SourceType::from_path(&lower)
            .map_err(|_| UnknownCause::SkippedFile)?
            .with_jsx(jsx);
        Ok(Read {
            imports: read(text, ty)?,
            facts: Facts::None,
        })
    }

    fn index<'t>(
        &self,
        tree: &'t Tree,
        _: &'t BTreeMap<&'t RepoPath, &'t Facts>,
    ) -> Box<dyn Lookup + 't> {
        Box::new(Index {
            scripts: tree.scripts().map(|files| (files, Resolver::new(files))),
            tree,
            projects: Projects::new(tree),
        })
    }
}

/// Whether the text can hold `import("x")` as a type. The module record lists every
/// other form of it.
fn import_call(text: &str) -> bool {
    text.match_indices("import")
        .any(|(at, word)| text[at + word.len()..].trim_start().starts_with(['(', '/']))
}

fn read(text: &str, ty: SourceType) -> Result<Vec<Import>, UnknownCause> {
    let arena = Allocator::default();
    let parsed = Parser::new(&arena, text, ty).parse();
    if parsed.fatal_error || !parsed.diagnostics.is_empty() {
        return Err(UnknownCause::ParseError);
    }
    let breaks: Vec<usize> = text.match_indices('\n').map(|(i, _)| i).collect();
    let line = |offset: u32| count(breaks.partition_point(|&b| b < offset as usize) + 1);
    let mut found = BTreeSet::new();
    for (specifier, requests) in &parsed.module_record.requested_modules {
        for request in requests {
            found.insert((
                line(request.span.start),
                Module::Literal(specifier.as_str().to_owned()),
            ));
        }
    }
    if !parsed.module_record.dynamic_imports.is_empty()
        || text.contains("require")
        || (ty.is_typescript() && import_call(text))
    {
        let built = SemanticBuilder::new()
            .with_build_nodes(true)
            .build(&parsed.program);
        let scopes = built.semantic.scoping();
        for node in built.semantic.nodes().iter() {
            let (start, module) = match node.kind() {
                AstKind::ImportExpression(call) => (call.span.start, requested(&call.source)),
                AstKind::TSImportType(ty) => (ty.span.start, literal(ty.source.value.as_str())),
                AstKind::TSImportEqualsDeclaration(import) => match &import.module_reference {
                    TSModuleReference::ExternalModuleReference(module) => {
                        (import.span.start, literal(module.expression.value.as_str()))
                    }
                    _ => continue,
                },
                AstKind::CallExpression(call) => {
                    let Expression::Identifier(callee) = &call.callee else {
                        continue;
                    };
                    if callee.name != "require" {
                        continue;
                    }
                    let own = callee
                        .reference_id
                        .get()
                        .is_some_and(|id| scopes.get_reference(id).symbol_id().is_some());
                    let request = call.arguments.first().and_then(|a| a.as_expression());
                    let module = match request {
                        // A local function of that name can load anything.
                        Some(source) if !own => requested(source),
                        _ => Module::Dynamic,
                    };
                    (call.span.start, module)
                }
                _ => continue,
            };
            found.insert((line(start), module));
        }
    }
    Ok(found
        .into_iter()
        .enumerate()
        .map(|(index, (line, module))| Import {
            line,
            module,
            names: vec![],
            index,
        })
        .collect())
}

/// A string with a lone surrogate has no text, so nothing can be looked up.
fn literal(text: Option<&str>) -> Module {
    text.map_or(Module::Dynamic, |text| Module::Literal(text.to_owned()))
}

fn requested(source: &Expression<'_>) -> Module {
    match source.get_inner_expression() {
        Expression::StringLiteral(text) => literal(text.value.as_str()),
        Expression::TemplateLiteral(text) if text.expressions.is_empty() => text
            .quasis
            .first()
            .and_then(|part| part.value.cooked.as_ref())
            .map_or(Module::Dynamic, |s| literal(s.as_str())),
        _ => Module::Dynamic,
    }
}

/// The resolver looks at paths and languages only, so the files carry no text.
pub(super) fn snapshot(tree: &Tree) -> Option<Snapshot> {
    let empty: Arc<str> = Arc::from("");
    let script = FileEntry::new(empty.clone(), Language::TypeScript);
    let files: BTreeMap<_, _> = tree
        .files()
        .keys()
        .filter(|path| match universal::classify(path) {
            SourceKind::Grammar(grammar) => Script.grammars().contains(&grammar),
            _ => false,
        })
        .map(|path| (path.clone(), script.clone()))
        .collect();
    let skipped = tree
        .skipped()
        .iter()
        .map(|(path, (reason, _))| (path.clone(), *reason))
        .collect();
    let policy = PolicySource::new(RepoPath::new("policy.toml").ok()?, empty);
    Some(Snapshot::new(files, skipped, BTreeSet::new(), policy))
}

struct Index<'t> {
    tree: &'t Tree,
    scripts: Option<(&'t Snapshot, Resolver<'t>)>,
    projects: Projects<'t>,
}

enum Found {
    File(RepoPath),
    Missing,
    Unclear,
}

impl Index<'_> {
    /// Settles a request that starts with a dot.
    fn relative(&self, importer: &RepoPath, spec: &str) -> Found {
        let Some((files, resolver)) = &self.scripts else {
            return Found::Unclear;
        };
        let first = match resolver.resolve(importer, Request::Script(spec)).target {
            Ok(path) => return Found::File(path),
            Err(Failure::Missing) => Found::Missing,
            Err(_) => return Found::Unclear,
        };
        // TypeScript names the emitted file: `./a.js` is `a.ts`.
        if typescript(importer) {
            for (emitted, sources) in EMITTED {
                let Some(stem) = spec.strip_suffix(emitted) else {
                    continue;
                };
                for source in sources {
                    let request = format!("{stem}{source}");
                    match resolver.resolve(importer, Request::Script(&request)).target {
                        Ok(path) => return Found::File(path),
                        Err(Failure::Missing) => {}
                        Err(_) => return Found::Unclear,
                    }
                }
                return first;
            }
        }
        // A file that is not a script, such as a style sheet, needs its full name.
        let dir = importer.as_str().rsplit_once('/').map_or("", |(d, _)| d);
        match super::config::join(dir, spec).and_then(|name| RepoPath::new(&name).ok()) {
            Some(path)
                if self.tree.files().contains_key(&path) && !files.files().contains_key(&path) =>
            {
                Found::File(path)
            }
            _ => first,
        }
    }

    /// Settles a path from the root of the project, with the rules for a relative one.
    fn rooted(&self, importer: &RepoPath, path: &str) -> Found {
        let up = "../".repeat(importer.as_str().matches('/').count());
        self.relative(importer, &format!("./{up}{path}"))
    }

    fn settle(&self, importer: &RepoPath, spec: &str) -> Resolved {
        let unknown = |reason| Resolved {
            unknown: vec![reason],
            ..Resolved::default()
        };
        let file = |path| Resolved {
            targets: vec![path],
            ..Resolved::default()
        };
        let external = Resolved {
            external: 1,
            ..Resolved::default()
        };
        if spec.starts_with('.') {
            return match self.relative(importer, spec) {
                Found::File(path) => file(path),
                Found::Missing | Found::Unclear => unknown(Reason::UnresolvedImport),
            };
        }
        if let Some((scheme, _)) = spec.split_once(':') {
            return if OUTSIDE.contains(&scheme) {
                external
            } else {
                unknown(Reason::UnresolvedImport)
            };
        }
        // An alias of an unreadable configuration cannot be ruled out, but a declared
        // package needs none.
        let candidates = self.projects.aliases(importer, spec);
        let mut files = BTreeSet::new();
        for candidate in candidates.iter().flatten() {
            match self.rooted(importer, candidate) {
                Found::File(path) => {
                    files.insert(path);
                }
                Found::Missing => {}
                Found::Unclear => return unknown(Reason::UnresolvedImport),
            }
        }
        match files.pop_first() {
            Some(path) if files.is_empty() => file(path),
            Some(_) => unknown(Reason::AmbiguousImport),
            None if BUILTIN.contains(&spec.split('/').next().unwrap_or_default())
                || self.projects.external(importer, spec) =>
            {
                external
            }
            None => unknown(Reason::UnresolvedImport),
        }
    }
}

impl Lookup for Index<'_> {
    fn resolve(&self, importer: &RepoPath, import: &Import) -> Resolved {
        match &import.module {
            Module::Dynamic => Resolved {
                unknown: vec![Reason::DynamicImport],
                ..Resolved::default()
            },
            Module::Literal(spec) => self.settle(importer, spec),
        }
    }
}

fn typescript(path: &RepoPath) -> bool {
    matches!(
        universal::classify(path),
        SourceKind::Grammar(Grammar::Typescript | Grammar::Tsx)
    )
}

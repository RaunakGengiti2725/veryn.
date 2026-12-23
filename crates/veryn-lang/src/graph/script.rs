//! Imports of TypeScript and JavaScript files.
//!
//! Static imports, exports from another module, type imports, `import x = require()`,
//! `require()` and `import()` are read. Requests made through other functions, such as
//! `import.meta.glob`, `require.resolve` or a mock library, are not imports here.

use super::{
    Facts, Import, Lookup, Module, Read, Reader, Reason, Resolved, Tree,
    config::Projects,
    count,
    workspace::{Need, Place, below},
};
use crate::{
    prescan,
    resolve::{Failure, Request, Resolver},
    universal::{self, Deadline, Grammar, SourceKind},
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
    thread,
};
use veryn_core::{
    evidence::UnknownCause,
    id::RepoPath,
    snapshot::{FileEntry, Language, PolicySource, Snapshot},
};

/// How long one path of tokens may be. The scan before the parser cannot tell a long flat
/// JSX element or list from a deep one, and [`prescan::MAX_DEPTH`] refuses many ordinary
/// files. A proof keeps that limit.
const MAX_CHAIN: usize = 16 * 1024;
/// The stack for a file above [`prescan::MAX_DEPTH`]: at least twice what the deepest
/// accepted file needs, because an overflow ends the whole process.
const STACK_SIZE: usize = 128 * 1024 * 1024;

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

    fn read(
        &self,
        grammar: Grammar,
        path: &RepoPath,
        bytes: &[u8],
        _: &Deadline,
    ) -> Result<Read, UnknownCause> {
        // JavaScript files hold JSX in practice, whatever their extension.
        let jsx = grammar != Grammar::Typescript;
        let (text, long) = match prescan::check_source(bytes, jsx) {
            Err(UnknownCause::DepthCap) => (prescan::check_chain(bytes, jsx, MAX_CHAIN)?, true),
            checked => (checked?, false),
        };
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let lower = path.as_str().to_ascii_lowercase();
        let ty = SourceType::from_path(&lower)
            .map_err(|_| UnknownCause::SkippedFile)?
            .with_jsx(jsx);
        Ok(Read {
            imports: if long {
                on_stack(STACK_SIZE, || read(text, ty))?
            } else {
                read(text, ty)?
            },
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

/// Runs `work` on its own thread, where a panic also ends. A stack that the system refuses
/// is a limit.
fn on_stack<T: Send>(
    size: usize,
    work: impl FnOnce() -> Result<T, UnknownCause> + Send,
) -> Result<T, UnknownCause> {
    thread::scope(|scope| {
        thread::Builder::new()
            .stack_size(size)
            .spawn_scoped(scope, work)
            .map_err(|_| UnknownCause::BudgetExceeded)?
            .join()
            .unwrap_or(Err(UnknownCause::FrontendPanic))
    })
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

    /// The one file in the directory of a package that all of its paths lead to.
    fn member(
        &self,
        importer: &RepoPath,
        dir: &str,
        paths: &[(Need, String)],
    ) -> Result<RepoPath, Reason> {
        let open = Err(Reason::UnresolvedImport);
        let mut files = BTreeSet::new();
        for (need, path) in paths {
            let found = match need {
                Need::Exact => match RepoPath::new(path) {
                    Ok(path) if self.tree.files().contains_key(&path) => Found::File(path),
                    _ => Found::Missing,
                },
                Need::Probed | Need::Agrees => self.rooted(importer, path),
            };
            match found {
                Found::File(path) => {
                    files.insert(path);
                }
                Found::Missing if *need == Need::Agrees => {}
                Found::Missing | Found::Unclear => return open,
            }
        }
        let Some(path) = files.pop_first() else {
            return open;
        };
        if !files.is_empty() {
            return Err(Reason::AmbiguousImport);
        }
        if !below(path.as_str(), dir) || self.declares_a_source(&path) {
            return open;
        }
        Ok(path)
    }

    /// Whether a declaration file stands beside the source that it describes.
    fn declares_a_source(&self, path: &RepoPath) -> bool {
        let ends = [".d.ts", ".d.mts", ".d.cts"];
        let stem = ends.iter().find_map(|end| path.as_str().strip_suffix(end));
        stem.is_some_and(|stem| {
            let sources = ["ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs"];
            sources.iter().any(|end| {
                RepoPath::new(&format!("{stem}.{end}"))
                    .is_ok_and(|p| self.tree.files().contains_key(&p))
            })
        })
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
        let builtin = BUILTIN.contains(&spec.split('/').next().unwrap_or_default());
        if files.is_empty() {
            match self.projects.place(importer, spec) {
                Place::Elsewhere => {}
                // Node takes its own module before a package of the project with that name.
                Place::Paths { dir, paths } if candidates.is_some() && !builtin => {
                    return match self.member(importer, &dir, &paths) {
                        Ok(path) => file(path),
                        Err(reason) => unknown(reason),
                    };
                }
                Place::Open | Place::Paths { .. } => return unknown(Reason::UnresolvedImport),
            }
        }
        match files.pop_first() {
            Some(path) if files.is_empty() => file(path),
            Some(_) => unknown(Reason::AmbiguousImport),
            None if builtin || self.projects.external(importer, spec) => external,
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Start, repeated opening, core and repeated closing of nested code.
    type Shape = (&'static str, &'static str, &'static str, &'static str);

    const DEEP: [Shape; 50] = [
        ("", "!", "import('x')", ""),
        ("", "- ", "import('x')", ""),
        ("", "typeof ", "import('x')", ""),
        ("", "await ", "import('x')", ""),
        ("", "new ", "a(import('x'))", ""),
        ("", "a=>", "import('x')", ""),
        ("", "async a=>", "import('x')", ""),
        ("", "a?b:", "import('x')", ""),
        ("", "a?", "import('x')", ":b"),
        ("", "a**", "import('x')", ""),
        ("", "a=", "import('x')", ""),
        ("", "a+", "import('x')", ""),
        ("", "a,", "import('x')", ""),
        ("", "a&&", "import('x')", ""),
        ("", "a??", "import('x')", ""),
        ("", "a:", "import('x')", ""),
        ("", "if(a)", "import('x')", ""),
        ("", "if(a);else ", "import('x')", ""),
        ("", "for(;;)", "import('x')", ""),
        ("", "while(a)", "import('x')", ""),
        ("", "", "import('x')", ".a"),
        ("", "", "import('x')", "()"),
        ("", "", "import('x')", "[0]"),
        ("", "", "import('x')", "!"),
        ("", "", "import('x')", "+a"),
        ("", "", "import('x')", " as A"),
        ("", "", "import('x')", "?.a"),
        ("", "", "import('x')", "``"),
        ("", "<a>", "{import('x')}", "</a>"),
        ("", "<a>{", "import('x')", "}</a>"),
        ("", "<a b=", "<a b={import('x')}/>", "/>"),
        ("", "(", "import('x')", ")"),
        ("", "[", "import('x')", "]"),
        ("", "a[", "import('x')", "]"),
        ("", "f(", "import('x')", ")"),
        ("", "new A(", "import('x')", ")"),
        ("", "({a:", "import('x')", "})"),
        ("", "`${", "import('x')", "}`"),
        ("", "()=>{", "import('x')", "}"),
        ("", "{", "import('x')", "}"),
        ("", "!- typeof!- typeof!- typeof(", "import('x')", ")"),
        ("", "new new new new new new(", "import('x')", ")"),
        ("", "function f(){", "import('x')", "}"),
        ("", "(class{a=", "import('x')", "})"),
        ("var ", "[a=", "import('x')", "]=b"),
        ("type T=", "keyof ", "import('x')", ""),
        ("type T=", "A extends B?C:", "import('x')", ""),
        ("type T=", "A<", "import('x')", " >"),
        ("type T=", "()=>", "import('x')", ""),
        ("type T=", "{a:", "import('x')", "}"),
    ];

    fn ty() -> SourceType {
        SourceType::tsx()
    }

    fn nested((start, open, core, close): Shape, n: usize) -> String {
        format!("{start}{}{core}{}", open.repeat(n), close.repeat(n))
    }

    fn accepted(text: &str) -> bool {
        prescan::check_chain(text.as_bytes(), true, MAX_CHAIN).is_ok()
    }

    /// The most levels of a shape that the scan accepts.
    fn deepest(shape: Shape) -> usize {
        let (mut low, mut high) = (0, MAX_CHAIN * 2);
        while high - low > 1 {
            let middle = usize::midpoint(low, high);
            if accepted(&nested(shape, middle)) {
                low = middle;
            } else {
                high = middle;
            }
        }
        low
    }

    /// An overflow would end the test process, so half of the stack has to be enough.
    #[test]
    fn the_deepest_accepted_files_need_less_than_half_of_the_stack() {
        for shape in DEEP {
            let n = deepest(shape);
            assert!(n > 200, "{shape:?} {n}");
            assert!(!accepted(&nested(shape, n + 1)), "{shape:?}");
            // The shape itself is valid, so the reader goes through the whole tree.
            let few = on_stack(STACK_SIZE / 2, || read(&nested(shape, 1), ty()));
            assert_eq!(few.map(|found| found.len()), Ok(1), "{shape:?}");
            // `[a=` has no valid deeper form here; a refusal by the parser is fine too.
            let text = nested(shape, n);
            let _ = on_stack(STACK_SIZE / 2, || read(&text, ty()));
            let open = &text[..text.len() - shape.3.len() * n];
            let _ = on_stack(STACK_SIZE / 2, || read(open, ty()));
        }
    }

    #[test]
    fn the_limit_is_exact_and_a_proof_keeps_its_own() {
        // The last word is not charged to the chain.
        let text = |n: usize| format!("{}a", "!".repeat(n));
        assert!(accepted(&text(MAX_CHAIN)));
        assert!(!accepted(&text(MAX_CHAIN + 1)));
        for (n, fits) in [(prescan::MAX_DEPTH, true), (prescan::MAX_DEPTH + 1, false)] {
            assert_eq!(
                prescan::check_source(text(n).as_bytes(), true).is_ok(),
                fits
            );
        }
        for (n, fits) in [(prescan::MAX_DEPTH, true), (prescan::MAX_DEPTH + 1, false)] {
            assert_eq!(accepted(&"(".repeat(n)), fits);
        }
        let path = RepoPath::new("a.ts").unwrap();
        let imports = |n: usize| {
            let text = format!("import './b';\n{};\n", text(n));
            Script
                .read(
                    Grammar::Typescript,
                    &path,
                    text.as_bytes(),
                    &Deadline::new(None),
                )
                .map(|read| read.imports.len())
        };
        assert_eq!(imports(MAX_CHAIN / 2), Ok(1));
        assert_eq!(imports(MAX_CHAIN * 2), Err(UnknownCause::DepthCap));
    }

    #[test]
    fn a_panic_on_the_large_stack_stays_inside() {
        let read = on_stack::<()>(STACK_SIZE, || panic!("inert"));
        assert_eq!(read, Err(UnknownCause::FrontendPanic));
    }
}

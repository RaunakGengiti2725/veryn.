// Judge for TypeScript and JavaScript: the TypeScript compiler reads the imports and resolves them.
// usage: node judge_ts.cjs <typescript.js> <linked copy of the repository> <out.tsv>
// Columns: from, first line, last line, line of the specifier, form, specifier, status, to, config
// status: file (a file of the repository), outside (a bare name that nothing here answers),
//         missing (relative or an alias, but no such file), dynamic (computed at run time)
// Also writes <out.tsv>.read.json: the version, every file that was read, and those with a syntax error. A file without any
// import has no row, so without this list nobody could say that it imports nothing.
const fs = require("fs"), path = require("path"), { execFileSync } = require("child_process");
const ts = require(path.resolve(process.argv[2]));
if (process.argv[3] === "--list") {
  // Several repositories in one process: lines "<folder>\t<out.tsv>".
  const { spawnSync } = require("child_process"), jobs = fs.readFileSync(process.argv[4], "utf8").split("\n").filter(Boolean).map((l) => l.split("\t"));
  for (const [folder, out] of jobs) { process.argv = [process.argv[0], process.argv[1], process.argv[2], folder, out]; delete require.cache[__filename]; require(__filename); }
  return;
}
const root = fs.realpathSync(process.argv[3]);
const tracked = fs.existsSync(root + ".files") ? fs.readFileSync(root + ".files", "utf8").split("\n").filter(Boolean)
  : execFileSync("git", ["-C", root, "ls-files", "-z"], { maxBuffer: 1 << 28 }).toString().split("\0").filter(Boolean);
const known = new Set(tracked);
const inside = (file) => { const r = path.relative(root, file); return r.startsWith("..") || path.isAbsolute(r) ? null : r.split(path.sep).join("/"); };

// The project that governs a file: the nearest one that includes it, also through references.
const configs = new Map();
function config(file) {
  if (!configs.has(file)) {
    const read = ts.readConfigFile(file, ts.sys.readFile);
    const parsed = ts.parseJsonConfigFileContent(read.config || {}, ts.sys, path.dirname(file), undefined, file);
    configs.set(file, { file, options: parsed.options, names: new Set(parsed.fileNames), references: (parsed.projectReferences || []).map((r) => ts.resolveProjectReferencePath(r)), errors: parsed.errors.length });
  }
  return configs.get(file);
}
function includes(c, file, seen = new Set()) {
  if (seen.has(c.file)) return null;
  seen.add(c.file);
  if (c.names.has(file)) return c;
  for (const r of c.references) if (fs.existsSync(r)) { const hit = includes(config(r), file, seen); if (hit) return hit; }
  return null;
}
function governing(file) {
  let nearest = null;
  for (let dir = path.dirname(file); ; dir = path.dirname(dir)) {
    for (const name of ["tsconfig.json", "jsconfig.json"]) {
      const at = path.join(dir, name);
      if (fs.existsSync(at)) { const c = config(at), hit = includes(c, file); if (hit) return [hit, "included"]; nearest = nearest || c; break; }
    }
    if (dir === root || dir === path.dirname(dir)) break;
  }
  return nearest ? [nearest, "nearest"] : [none, "none"];
}
const none = { file: "", options: { module: ts.ModuleKind.ESNext, moduleResolution: ts.ModuleResolutionKind.Bundler, allowJs: true, resolveJsonModule: true } };

const caches = new Map();
const cache = (c) => { if (!caches.has(c.file)) caches.set(c.file, ts.createModuleResolutionCache(root, (x) => x, c.options)); return caches.get(c.file); };
const isFile = (p) => { try { return fs.statSync(p).isFile(); } catch { return false; } };

// Files that a bundler loads but the compiler has no type for: the exact path, without a query.
function asset(spec, from, options) {
  const plain = spec.replace(/[?#].*$/, ""), tries = [];
  if (/^\.\.?(\/|$)/.test(plain)) tries.push(path.resolve(path.dirname(from), plain));
  else {
    const base = options.pathsBasePath || options.baseUrl;
    const match = Object.keys(options.paths || {}).map((p) => { const star = p.indexOf("*"); if (star < 0) return p === plain ? [p, "", Infinity] : null; const [a, b] = [p.slice(0, star), p.slice(star + 1)]; return plain.length >= a.length + b.length && plain.startsWith(a) && plain.endsWith(b) ? [p, plain.slice(a.length, plain.length - b.length), a.length] : null; }).filter(Boolean).sort((a, b) => b[2] - a[2])[0];
    if (match) for (const to of options.paths[match[0]]) tries.push(path.resolve(options.baseUrl || base, to.replace("*", () => match[1])));
    if (options.baseUrl) tries.push(path.resolve(options.baseUrl, plain));
    if (/^(@[^/]+\/)?[^./@][^/]*\/./.test(plain)) for (let dir = path.dirname(from); ; dir = path.dirname(dir)) { tries.push(path.join(dir, "node_modules", plain)); if (dir === root || dir === path.dirname(dir)) break; }
  }
  const hit = tries.find(isFile);
  return hit && fs.realpathSync(hit);
}

const rows = [];
const parseErrors = [], read = [];
for (const name of tracked) {
  if (!/\.([cm]?[jt]s|[jt]sx)$/.test(name) || fs.lstatSync(path.join(root, name)).isSymbolicLink()) continue;
  const file = path.join(root, name), text = fs.readFileSync(file, "utf8"), [c, how] = governing(file);
  const format = ts.getImpliedNodeFormatForFile(file, cache(c).getPackageJsonInfoCache?.(), ts.sys, c.options);
  const source = ts.createSourceFile(file, text, { languageVersion: ts.ScriptTarget.Latest, impliedNodeFormat: format, setExternalModuleIndicator: ts.getSetExternalModuleIndicator?.(c.options) }, true);
  read.push(name);
  if (source.parseDiagnostics?.length) parseErrors.push(name);
  const line = (at) => source.getLineAndCharacterOfPosition(at).line + 1;
  const add = (node, form, arg) => {
    const span = [line(node.getStart(source)), line(node.getEnd()), arg ? line(arg.getStart(source)) : line(node.getStart(source))];
    if (!arg || !ts.isStringLiteralLike(arg)) return rows.push([name, ...span, form, arg ? arg.getText(source).replace(/\s+/g, " ").slice(0, 80) : "", "dynamic", "", c.file && inside(c.file)]);
    const spec = arg.text;
    let mode; try { mode = ts.getModeForUsageLocation(source, arg, c.options); } catch { mode = undefined; }
    const hit = ts.resolveModuleName(spec, file, c.options, ts.sys, cache(c), undefined, mode).resolvedModule;
    let to = hit ? inside(hit.resolvedFileName) : null;
    if (!to) { const other = asset(spec, file, c.options); to = other ? inside(other) : null; }
    const project = /^[./#~]/.test(spec) || Object.keys(c.options.paths || {}).some((p) => p !== "*" && spec.startsWith(p.split("*")[0]));
    const status = to ? (known.has(to) ? "file" : "untracked") : project ? "missing" : "outside";
    rows.push([name, ...span, form, spec, status, to || "", (c.file && inside(c.file)) + ":" + how]);
  };
  const visit = (node) => {
    if (ts.isImportDeclaration(node)) add(node, "import", node.moduleSpecifier);
    else if (ts.isExportDeclaration(node) && node.moduleSpecifier) add(node, "export", node.moduleSpecifier);
    else if (ts.isImportEqualsDeclaration(node) && ts.isExternalModuleReference(node.moduleReference)) add(node, "import=", node.moduleReference.expression);
    else if (ts.isImportTypeNode(node)) add(node, "type", ts.isLiteralTypeNode(node.argument) ? node.argument.literal : undefined);
    else if (ts.isCallExpression(node)) {
      const callee = node.expression, arg = node.arguments[0];
      if (callee.kind === ts.SyntaxKind.ImportKeyword) add(node, "dynamic", arg);
      else if (ts.isIdentifier(callee) && callee.text === "require" && node.arguments.length) add(node, "require", arg);
      else if (ts.isPropertyAccessExpression(callee) && arg && ts.isStringLiteralLike(arg)) {
        const owner = callee.expression.getText(source), own = callee.name.text;
        if (owner === "require" && own === "resolve") add(node, "other:resolve", arg);
        else if (/^(vi|jest)$/.test(owner) && /mock|unmock|importActual|requireActual|importMock/i.test(own)) add(node, "other:mock", arg);
        else if (owner === "import.meta" && own === "glob") rows.push([name, line(node.getStart(source)), line(node.getEnd()), line(arg.getStart(source)), "other:glob", arg.text, "dynamic", "", ""]);
      }
    } else if (ts.isNewExpression(node) && ts.isIdentifier(node.expression) && node.expression.text === "URL" && node.arguments?.length === 2 && ts.isStringLiteralLike(node.arguments[0]) && node.arguments[1].getText(source) === "import.meta.url") add(node, "other:url", node.arguments[0]);
    else if (ts.isModuleDeclaration(node) && ts.isStringLiteral(node.name) && /^\./.test(node.name.text)) add(node, "other:augment", node.name);
    ts.forEachChild(node, visit);
  };
  visit(source);
  for (const r of source.referencedFiles) rows.push([name, line(r.pos), line(r.end), line(r.pos), "other:reference", r.fileName, "dynamic", "", ""]);
}
fs.writeFileSync(process.argv[4], rows.map((r) => r.map((x) => String(x ?? "").replace(/[\t\n]/g, " ")).join("\t")).join("\n") + "\n", { flag: "wx" });
fs.writeFileSync(process.argv[4] + ".read.json", JSON.stringify({ program: `TypeScript ${ts.version}`, read, errors: parseErrors }) + "\n", { flag: "wx" });
const by = {}; for (const r of rows) by[r[6]] = (by[r[6]] || 0) + 1;
if (!process.env.QUIET) console.log(`TypeScript ${ts.version}: ${rows.length} imports`, by, `${configs.size} configs, with errors: ${[...configs.values()].filter((c) => c.errors).map((c) => inside(c.file)).join(" ") || "none"}; syntax errors in ${parseErrors.length} files ${parseErrors.slice(0, 5).join(" ")}`);

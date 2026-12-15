// Turns the text of a `veryn analyze --format json` report into a flat list of
// findings. Pure: no editor API, no file access. The report is untrusted data,
// so every field is type-checked and every string is bounded before use.

export const SUPPORTED_SCHEMAS = ['veryn.analysis/0', 'veryn.analysis/1'];
export const MAX_REPORT_BYTES = 32 * 1024 * 1024;
export const MAX_FINDINGS = 5000;
const MAX_TEXT = 300;
const MAX_EVIDENCE_LINES = 30;
const MAX_NOTES = 20;

/** The only result classes that count as passing (docs/report-format.md). */
const PASSING = new Set(['EstablishedUnderModel', 'BoundedCheckCompleted']);
/** Result classes where the CLI also suggests adding a check. */
const FIXABLE = new Set(['StaticCandidate', 'ReproducedViolation', 'ReproducedRegression']);

export interface Finding {
  /** Workspace-relative path with forward slashes; already checked by `pathProblem`. */
  path: string;
  /** One-based line. 1 when the report gave no position. */
  line: number;
  /** One-based column counted in UTF-8 bytes, as the report writes it. */
  column: number;
  /** False when the report named only the file. */
  located: boolean;
  /** For example `StaticCandidate` or `Unknown(DynamicCall)`. */
  label: string;
  passing: boolean;
  /** True for every "could not decide" result: Unknown, coverage gaps, unmodeled sinks. */
  unknown: boolean;
  /** What the finding is about, for example `sink query`. */
  subject: string;
  id?: string;
  evidence: string[];
  fix: string;
}

export type Parsed =
  | {
      ok: true;
      schema: string;
      findings: Finding[];
      /** Things worth knowing that do not make the result incomplete. */
      notes: string[];
      /** Reasons why the findings do not cover everything: refused entries, parts that were not analysed. */
      incomplete: string[];
      /** Results left out because of `MAX_FINDINGS`. Passing ones are left out first. */
      hidden: { open: number; passing: number };
    }
  | { ok: false; message: string; unsupported?: true };

type Json = unknown;
type Obj = Record<string, Json>;

function obj(v: Json): Obj | undefined {
  return typeof v === 'object' && v !== null && !Array.isArray(v) ? (v as Obj) : undefined;
}

function arr(v: Json): Json[] {
  return Array.isArray(v) ? v : [];
}

/** Bounds a report string and makes control and direction-override characters visible. */
export function clean(s: string): string {
  const cut = s.length > MAX_TEXT ? `${s.slice(0, MAX_TEXT)}\u2026` : s;
  return cut.replace(
    /[\u0000-\u001f\u007f-\u009f\u061c\u200e\u200f\u2028\u2029\u202a-\u202e\u2066-\u2069]/g,
    (c) => `\\u{${c.charCodeAt(0).toString(16)}}`,
  );
}

function str(v: Json): string | undefined {
  return typeof v === 'string' ? clean(v) : undefined;
}

function strs(v: Json): string[] {
  return arr(v).flatMap((x) => str(x) ?? []);
}

/**
 * Says why a report path must not be used, or returns undefined when it is a
 * plain relative path. Same rules as the analyzer's repository paths, plus
 * Windows drive prefixes.
 */
export function pathProblem(p: Json, windows = process.platform === 'win32'): string | undefined {
  if (typeof p !== 'string' || p === '') return 'not a path';
  if (p.length > MAX_TEXT || clean(p) !== p) return 'unusual characters or length';
  if (p.includes('\\')) return 'backslash';
  // Elsewhere `a:b.ts` is an ordinary file name, and the analyzer reports it as written.
  if (p.startsWith('/') || (windows && /^[A-Za-z]:/.test(p))) return 'absolute path';
  for (const segment of p.split('/')) {
    if (segment === '..') return 'leaves the workspace';
    if (segment === '' || segment === '.') return 'not a canonical path';
  }
  return undefined;
}

interface At {
  path: string;
  line: number;
  column: number;
}

/** Parses `path:line:column`. The path may itself contain colons. */
function parseAt(v: Json): At | string {
  if (typeof v !== 'string') return 'no position';
  const m = /^([\s\S]+):([1-9]\d{0,8}):([1-9]\d{0,8})$/.exec(v);
  if (!m) return 'position is not path:line:column';
  const problem = pathProblem(m[1]);
  if (problem) return problem;
  return { path: m[1] as string, line: Number(m[2]), column: Number(m[3]) };
}

interface Verdict {
  label: string;
  passing: boolean;
  unknown: boolean;
  /** The result class when the state is a known resolved one. */
  resolved?: string;
}

/** Reads a task state. Anything not recognised is reported as such and never passes. */
export function verdict(state: Json): Verdict {
  const none = { passing: false, unknown: false };
  if (state === 'Unresolved') return { ...none, label: 'Unresolved' };
  const o = obj(state);
  const keys = o ? Object.keys(o) : [];
  if (!o || keys.length !== 1) return { ...none, label: 'Unrecognised state' };
  if (keys[0] === 'Unknown') {
    const causes = strs(o['Unknown']);
    return {
      label: `Unknown(${causes.join(', ') || 'no cause recorded'})`,
      passing: false,
      unknown: true,
    };
  }
  if (keys[0] === 'Conflict') return { ...none, label: 'Conflict' };
  const resolved = keys[0] === 'Resolved' ? str(o['Resolved']) : undefined;
  if (resolved === undefined) return { ...none, label: 'Unrecognised state' };
  if (PASSING.has(resolved)) return { label: resolved, passing: true, unknown: false, resolved };
  if (FIXABLE.has(resolved)) return { ...none, label: resolved, resolved };
  return { ...none, label: `Unrecognised result ${resolved}` };
}

const plural = (n: number, one: string, many: string): string => `${n} ${n === 1 ? one : many}`;

/** Shows the first few names of a list and counts the rest. */
function some(names: string[]): string {
  const more = names.length > 5 ? ` and ${names.length - 5} more` : '';
  return names.slice(0, 5).join(', ') + more;
}

class Collector {
  readonly notes: string[] = [];
  readonly incomplete: string[] = [];
  /** Paths the shared route produced a report for. */
  readonly shared = new Set<string>();
  /** Paths that are counted in a note and get no diagnostic of their own. */
  readonly quiet = new Set<string>();
  private readonly open: [number, Finding][] = [];
  private readonly passing: [number, Finding][] = [];
  private readonly hidden = { open: 0, passing: 0 };
  private readonly seen = new Set<string>();
  private readonly openPaths = new Set<string>();
  private readonly later: { where: string; path: Json; label: string; unlessShared: boolean }[] = [];
  private order = 0;
  private refused = 0;
  private repeats = 0;

  /** `ignore` is the report file itself, which must never be reported. */
  constructor(readonly ignore: string | undefined) {}

  add(f: Finding): void {
    if (f.path === this.ignore) return;
    const key = JSON.stringify([f.path, f.line, f.column, f.located, f.label, f.subject, f.id]);
    if (this.seen.has(key)) {
      this.repeats += 1;
      return;
    }
    this.seen.add(key);
    if (!f.passing) this.openPaths.add(f.path);
    const list = f.passing ? this.passing : this.open;
    if (list.length >= MAX_FINDINGS) this.hidden[f.passing ? 'passing' : 'open'] += 1;
    else list.push([this.order++, f]);
  }

  refuse(where: string, why: string): void {
    this.refused += 1;
    if (this.refused <= MAX_NOTES) this.gap(`Refused ${where}: ${why}`);
  }

  /** Records one reason why the result is incomplete, once. */
  gap(text: string): void {
    if (!this.incomplete.includes(text)) this.incomplete.push(text);
  }

  /**
   * A whole-file gap that is only worth a diagnostic when nothing else that
   * is not a pass was reported for the file.
   */
  gapUnlessOpen(where: string, path: Json, label: string, unlessShared = false): void {
    this.later.push({ where, path, label, unlessShared });
  }

  finish(): { findings: Finding[]; hidden: { open: number; passing: number } } {
    for (const g of this.later) {
      const known = typeof g.path === 'string';
      if (known && (this.openPaths.has(g.path as string) || this.quiet.has(g.path as string))) continue;
      if (known && g.unlessShared && this.shared.has(g.path as string)) continue;
      unknown(this, g.where, g.path, g.label, 'whole file', true);
    }
    if (this.refused > MAX_NOTES) this.gap(`Refused ${this.refused - MAX_NOTES} further entries`);
    if (this.repeats) this.notes.push(`${plural(this.repeats, 'repeated entry was', 'repeated entries were')} merged`);
    // Non-passes fill the list first; passing results take what room is left.
    const room = MAX_FINDINGS - this.open.length;
    this.hidden.passing += Math.max(this.passing.length - room, 0);
    const kept = [...this.open, ...this.passing.slice(0, Math.max(room, 0))].sort((a, b) => a[0] - b[0]);
    if (this.hidden.open) {
      this.gap(`${plural(this.hidden.open, 'result that is not a pass is', 'results that are not passes are')} not shown`);
    }
    return { findings: kept.map(([, f]) => f), hidden: this.hidden };
  }
}

/** Compact JSON of a report value. Serialising a very deeply nested value can fail. */
function shown(v: Json): string {
  try {
    return clean(JSON.stringify(v));
  } catch {
    return '(too deeply nested to show)';
  }
}

function evidenceLines(o: Obj): string[] {
  const out: string[] = [];
  const req = obj(o['requirement']);
  if (req) {
    const who = str(req['principal']);
    out.push(
      `requires ${str(req['pred']) ?? '?'} for action ${str(req['action']) ?? '?'}` +
        `${who ? ` by ${who}` : ''} on ${str(req['resource']) ?? '(no resource)'}`,
    );
  }
  for (const raw of arr(o['evidence'])) {
    const e = obj(raw);
    if (!e) continue;
    out.push(`${str(e['class']) ?? '?'} from checker ${str(e['checker']) ?? '?'}`);
    const assumptions = strs(e['assumptions']);
    if (assumptions.length) out.push(`assumes ${assumptions.join(', ')}`);
    if (obj(e['bounds'])) out.push(`within bounds ${shown(e['bounds'])}`);
    for (const raw of arr(e['fact_origins'])) {
      const f = obj(raw);
      if (f) out.push(`fact ${str(f['fact']) ?? '?'} from ${str(f['at']) ?? '?'}`);
    }
    for (const raw of arr(obj(e['path_witness'])?.['steps'])) {
      const s = obj(raw);
      if (s) out.push(`path step at ${str(s['at']) ?? '?'}: ${str(s['note']) ?? ''}`);
    }
    for (const raw of arr(e['near_misses'])) {
      const n = obj(raw);
      if (!n) continue;
      const guard = str(obj(n['guard'])?.['callee_hint']) ?? '?';
      out.push(`near miss: guard ${guard} at ${str(n['at']) ?? '?'} covers ${str(n['covers']) ?? '?'}`);
    }
    for (const cause of strs(e['unknown_causes'])) out.push(`unknown cause ${cause}`);
  }
  for (const raw of arr(o['taints'])) {
    const t = obj(raw);
    if (t) out.push(`uncertainty ${str(t['cause']) ?? '?'} reached from ${str(t['at']) ?? '?'}`);
  }
  if (out.length > MAX_EVIDENCE_LINES) {
    const more = out.length - MAX_EVIDENCE_LINES;
    out.length = MAX_EVIDENCE_LINES;
    out.push(`${more} more lines not shown`);
  }
  return out;
}

/**
 * The report carries no fix text. Like `veryn explain`, this restates the
 * requirement as advice for the three failing classes and declines otherwise.
 */
function fixFor(v: Verdict, o: Obj, at: string): string {
  if (v.passing) return 'None needed: this result counts as passing under its recorded assumptions or bounds.';
  if (v.unknown) return 'None: Unknown is not a pass. Resolve the named reasons, then run veryn again.';
  if (!v.resolved) return `None: ${v.label} is not a pass.`;
  const req = obj(o['requirement']) ?? {};
  const who = str(req['principal']);
  return (
    `Check ${str(req['pred']) ?? '?'} for action ${str(req['action']) ?? '?'}` +
    `${who ? ` by ${who}` : ''} on ${str(req['resource']) ?? '(no resource)'}` +
    ` before every path reaches ${at}. Advisory only: run veryn again to see the new result.`
  );
}

const NO_FIX_UNKNOWN = 'None: this is not a pass. Resolve the named reason, then run veryn again.';

/**
 * Adds a result that could not be decided. `place` is a `path:line:column`
 * position, or a bare path when `wholeFile` is set.
 */
function unknown(c: Collector, where: string, place: Json, label: string, subject: string, wholeFile = false): void {
  const problem = wholeFile ? pathProblem(place) : undefined;
  const loc = wholeFile ? { path: place as string, line: 1, column: 1 } : parseAt(place);
  if (problem || typeof loc === 'string') return c.refuse(where, problem ?? (loc as string));
  c.add({ ...loc, located: !wholeFile, label, passing: false, unknown: true, subject, evidence: [], fix: NO_FIX_UNKNOWN });
}

/** Reads one deep report. Returns a message when its shape is not usable. */
function deep(c: Collector, report: Obj, where: string): string | undefined {
  const coverage = obj(report['coverage']);
  if (!Array.isArray(report['obligations']) || !Array.isArray(report['unknowns']) || !coverage) {
    return `${where} lacks obligations, unknowns or coverage`;
  }
  report['obligations'].forEach((raw, i) => {
    const at = `${where}obligations[${i}]`;
    const o = obj(raw);
    const site = obj(o?.['site']);
    if (!o || !site) return c.refuse(at, 'not an obligation');
    const loc = parseAt(site['at']);
    if (typeof loc === 'string') return c.refuse(at, loc);
    const v = verdict(o['state']);
    c.add({
      ...loc,
      located: true,
      label: v.label,
      passing: v.passing,
      unknown: v.unknown,
      subject: `${str(site['kind']) ?? 'site'} ${str(site['callee_hint']) ?? ''}`.trim(),
      id: str(o['id']),
      evidence: evidenceLines(o),
      fix: fixFor(v, o, `${loc.path}:${loc.line}:${loc.column}`),
    });
  });
  report['unknowns'].forEach((raw, i) => {
    const at = `${where}unknowns[${i}]`;
    const u = obj(raw);
    if (!u) return c.refuse(at, 'not an object');
    const label = `Unknown(${str(u['cause']) ?? 'no cause recorded'})`;
    const fn = str(obj(u['function'])?.['qualified_symbol']);
    const whole = u['at'] === null || u['at'] === undefined;
    unknown(c, at, whole ? u['path'] : u['at'], label, fn ? `in ${fn}` : 'observation', whole);
  });
  arr(coverage['unmodeled_sinks']).forEach((raw, i) => {
    const s = obj(raw);
    const hint = str(obj(s?.['site'])?.['callee_hint']) ?? '';
    unknown(c, `${where}coverage.unmodeled_sinks[${i}]`, s?.['at'], 'UnmodeledSink', `sink ${hint}`.trim());
  });

  // Functions whose analysis was partial or unknown, gathered into one gap per file.
  const partial = new Map<Json, Set<string>>();
  const record = (at: string, key: Json, coverage: string): void => {
    const k = obj(key);
    const path = k?.['repo_path'];
    if (pathProblem(path)) return c.refuse(at, pathProblem(path) as string);
    const names = partial.get(path) ?? new Set<string>();
    partial.set(path, names.add(`${str(k?.['qualified_symbol']) ?? '?'} (${coverage})`));
  };
  arr(report['functions']).forEach((raw, i) => {
    const f = obj(raw);
    if (f?.['coverage'] !== 'Complete') record(`${where}functions[${i}]`, f?.['key'], str(f?.['coverage']) ?? 'not stated');
  });
  arr(coverage['unknown_functions']).forEach((raw, i) => record(`${where}coverage.unknown_functions[${i}]`, raw, 'Unknown'));
  for (const [path, names] of partial) {
    unknown(c, `${where}functions`, path, `CoverageGap(functions not fully analysed: ${some([...names])})`, 'whole file', true);
  }

  const excluded = strs(coverage['excluded_dirs']);
  if (excluded.length) c.gap(`Excluded directories were not analysed: ${some(excluded)}`);
  arr(coverage['skipped_files']).forEach((raw, i) => {
    const s = obj(raw);
    const label = `CoverageGap(skipped: ${str(s?.['reason']) ?? 'no reason recorded'})`;
    c.gapUnlessOpen(`${where}coverage.skipped_files[${i}]`, s?.['path'], label, true);
  });
  return undefined;
}

function project(c: Collector, report: Obj): string | undefined {
  const analysis = report['analysis'];
  if (obj(analysis)) {
    const problem = deep(c, obj(analysis) as Obj, 'analysis.');
    if (problem) return problem;
  } else if (analysis === null) {
    c.gap(`No deep analysis in this report (policy status: ${str(report['policy_status']) ?? 'not stated'})`);
  } else {
    return 'analysis is neither a report nor null';
  }
  for (const [path, raw] of Object.entries(obj(report['shared']) ?? {})) {
    const where = `shared[${clean(path)}]`;
    const file = obj(raw);
    if (pathProblem(path) || !file) {
      c.refuse(where, pathProblem(path) ?? 'not an object');
      continue;
    }
    const inner = obj(file['report']);
    const problem = inner ? deep(c, inner, `${where}.`) : undefined;
    if (!inner || problem) {
      const why = problem ?? `shared analysis failed: ${str(file['failure']) ?? 'no reason recorded'}`;
      unknown(c, where, path, `Unknown(${why})`, 'whole file', true);
    } else {
      c.shared.add(path);
    }
    arr(file['unmatched']).forEach((raw, i) => {
      const u = obj(raw);
      const causes = strs(u?.['causes']).join(', ') || 'no cause recorded';
      unknown(c, `${where}.unmatched[${i}]`, u?.['at'], `Unknown(${causes})`, `call ${str(u?.['callee']) ?? ''}`.trim());
    });
  }
  arr(report['syntax_sinks']).forEach((raw, i) => {
    const s = obj(raw);
    const v = verdict(s?.['state']);
    // A syntax observation is never a verification result, so it cannot pass.
    const label = v.unknown ? v.label : 'Unknown(unrecognised syntax state)';
    unknown(c, `syntax_sinks[${i}]`, s?.['at'], label, `call ${str(s?.['callee']) ?? ''}`.trim());
  });
  const guards = arr(report['syntax_guards']).length;
  if (guards) c.notes.push(`${plural(guards, 'guard call', 'guard calls')} seen by syntax only: not a proof of anything`);

  // A missing coverage section, or a missing field in it, counts as not complete.
  const coverage = obj(report['coverage']) ?? {};
  if (coverage['enumeration_complete'] !== true || coverage['lower_bound'] !== false) {
    c.gap('Counts are a lower bound: the list of files and sinks is not complete');
  }
  if (coverage['matching_available'] !== true) {
    c.gap('No policy was available, so calls were not matched against requirements');
  }
  const missed = coverage['unanalyzed_sink_sites'];
  if (typeof missed !== 'number') c.gap('The number of sink sites that were not analysed is not stated');
  else if (missed > 0) c.gap(`${plural(missed, 'sink site was', 'sink sites were')} not analysed`);
  const excluded = strs(coverage['excluded_dirs']);
  if (excluded.length) c.gap(`Excluded directories were not analysed: ${some(excluded)}`);

  // Files that are not source code are counted, not flagged one by one.
  const nonSource = Object.keys(obj(coverage['non_source']) ?? {});
  const unknownLanguage: string[] = [];
  arr(coverage['files']).forEach((raw, i) => {
    const row = obj(raw);
    if (!row) return c.refuse(`coverage.files[${i}]`, 'not an object');
    arr(row['diagnostics']).forEach((raw, j) => {
      const d = obj(raw);
      const label = `Unknown(${str(d?.['cause']) ?? 'no cause recorded'})`;
      unknown(c, `coverage.files[${i}].diagnostics[${j}]`, d?.['at'], label, 'observation');
    });
    const status = str(row['status']) ?? 'not stated';
    const causes = strs(row['causes']);
    const where = `coverage.files[${i}]`;
    if (status === 'skipped' && causes.join() === 'unknown_language' && !pathProblem(row['path'])) {
      if (row['path'] !== c.ignore) unknownLanguage.push(row['path'] as string);
    } else if (status !== 'indexed') {
      c.gapUnlessOpen(where, row['path'], `CoverageGap(${status}: ${causes.join(', ') || 'no cause recorded'})`);
    }
    const sinks = row['unanalyzed_sink_sites'];
    if (typeof sinks === 'number' && sinks > 0) {
      c.gapUnlessOpen(where, row['path'], `CoverageGap(${plural(sinks, 'sink site', 'sink sites')} not analysed)`);
    }
  });
  for (const path of [...nonSource, ...unknownLanguage]) c.quiet.add(path);
  if (unknownLanguage.length) {
    c.notes.push(`${plural(unknownLanguage.length, 'file of unknown language was', 'files of unknown language were')} skipped: ${some(unknownLanguage)}`);
  }
  if (nonSource.length) c.notes.push(`${plural(nonSource.length, 'non-source file was', 'non-source files were')} not analysed`);
  return undefined;
}

/**
 * Parses report text. A report with an unsupported schema yields one message
 * and no findings. `ignore` is the report's own path, when it lies in the
 * analysed folder.
 */
export function parseReport(text: string, ignore?: string): Parsed {
  if (text.length > MAX_REPORT_BYTES) return { ok: false, message: 'The veryn report is too large to read.' };
  let root: Obj | undefined;
  try {
    root = obj(JSON.parse(text));
  } catch {
    root = undefined;
  }
  if (!root) return { ok: false, message: 'The veryn report is not a JSON object.' };
  const schema = root['schema'];
  if (typeof schema !== 'string' || !SUPPORTED_SCHEMAS.includes(schema)) {
    const got = typeof schema === 'string' ? `"${clean(schema)}"` : 'no schema';
    return {
      ok: false,
      unsupported: true,
      message: `Unsupported veryn report: found ${got}, this extension reads ${SUPPORTED_SCHEMAS.join(' and ')}.`,
    };
  }
  const c = new Collector(ignore);
  let problem: string | undefined;
  if (schema === 'veryn.analysis/0') {
    problem = deep(c, root, '');
    if (!arr(obj(root['coverage'])?.['files']).length) c.gap('The report lists no analysed files');
  } else {
    problem = project(c, root);
  }
  if (problem) return { ok: false, message: `The veryn report is malformed: ${problem}.` };
  return { ok: true, schema, notes: c.notes, incomplete: c.incomplete, ...c.finish() };
}

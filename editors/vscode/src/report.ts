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
  | { ok: true; schema: string; findings: Finding[]; notes: string[] }
  | { ok: false; message: string };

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
export function pathProblem(p: Json): string | undefined {
  if (typeof p !== 'string' || p === '') return 'not a path';
  if (p.length > MAX_TEXT || clean(p) !== p) return 'unusual characters or length';
  if (p.includes('\\')) return 'backslash';
  if (p.startsWith('/') || /^[A-Za-z]:/.test(p)) return 'absolute path';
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

class Collector {
  readonly findings: Finding[] = [];
  readonly notes: string[] = [];
  private readonly seen = new Set<string>();
  private readonly open = new Set<string>();
  private refused = 0;
  private overflow = 0;

  add(f: Finding): void {
    const key = JSON.stringify([f.path, f.line, f.column, f.label, f.subject, f.id]);
    if (this.seen.has(key)) return;
    this.seen.add(key);
    if (this.findings.length >= MAX_FINDINGS) {
      this.overflow += 1;
      return;
    }
    this.findings.push(f);
    if (!f.passing) this.open.add(f.path);
  }

  refuse(where: string, why: string): void {
    this.refused += 1;
    if (this.refused <= MAX_NOTES) this.notes.push(`Refused ${where}: ${why}`);
  }

  note(text: string): void {
    this.notes.push(text);
  }

  finish(): void {
    if (this.refused > MAX_NOTES) {
      this.notes.push(`Refused ${this.refused - MAX_NOTES} further entries`);
    }
    if (this.overflow > 0) {
      this.notes.push(`${this.overflow} entries beyond the first ${MAX_FINDINGS} are not shown`);
    }
  }

  /** True when the file already has a finding that is not a pass. */
  hasOpen(path: string): boolean {
    return this.open.has(path);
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
    if (obj(e['bounds'])) out.push(`within bounds ${clean(JSON.stringify(e['bounds']))}`);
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

function unknownAt(c: Collector, where: string, at: Json, label: string, subject: string): void {
  const loc = parseAt(at);
  if (typeof loc === 'string') return c.refuse(where, loc);
  c.add({ ...loc, located: true, label, passing: false, unknown: true, subject, evidence: [], fix: NO_FIX_UNKNOWN });
}

function fileLevel(c: Collector, where: string, path: Json, label: string, subject: string): void {
  const problem = pathProblem(path);
  if (problem) return c.refuse(where, problem);
  c.add({
    path: path as string,
    line: 1,
    column: 1,
    located: false,
    label,
    passing: false,
    unknown: true,
    subject,
    evidence: [],
    fix: NO_FIX_UNKNOWN,
  });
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
    const subject = fn ? `in ${fn}` : 'observation';
    if (u['at'] === null || u['at'] === undefined) fileLevel(c, at, u['path'], label, subject);
    else unknownAt(c, at, u['at'], label, subject);
  });
  arr(coverage['unmodeled_sinks']).forEach((raw, i) => {
    const s = obj(raw);
    const hint = str(obj(s?.['site'])?.['callee_hint']) ?? '';
    unknownAt(c, `${where}coverage.unmodeled_sinks[${i}]`, s?.['at'], 'UnmodeledSink', `sink ${hint}`.trim());
  });
  return undefined;
}

/** File-level gaps wait until the end so they do not repeat a located finding. */
type Gap = { where: string; path: Json; label: string };

function project(c: Collector, report: Obj): string | undefined {
  const gaps: Gap[] = [];
  const analysis = report['analysis'];
  if (obj(analysis)) {
    const problem = deep(c, obj(analysis) as Obj, 'analysis.');
    if (problem) return problem;
  } else if (analysis === null) {
    c.note(`No deep analysis in this report (policy status: ${str(report['policy_status']) ?? 'not stated'})`);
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
      fileLevel(c, where, path, `Unknown(${why})`, 'whole file');
    }
    arr(file['unmatched']).forEach((raw, i) => {
      const u = obj(raw);
      const causes = strs(u?.['causes']).join(', ') || 'no cause recorded';
      unknownAt(c, `${where}.unmatched[${i}]`, u?.['at'], `Unknown(${causes})`, `call ${str(u?.['callee']) ?? ''}`.trim());
    });
  }
  arr(report['syntax_sinks']).forEach((raw, i) => {
    const s = obj(raw);
    const v = verdict(s?.['state']);
    // A syntax observation is never a verification result, so it cannot pass.
    const label = v.unknown ? v.label : 'Unknown(unrecognised syntax state)';
    unknownAt(c, `syntax_sinks[${i}]`, s?.['at'], label, `call ${str(s?.['callee']) ?? ''}`.trim());
  });
  arr(obj(report['coverage'])?.['files']).forEach((raw, i) => {
    const row = obj(raw);
    if (!row) return c.refuse(`coverage.files[${i}]`, 'not an object');
    arr(row['diagnostics']).forEach((raw, j) => {
      const d = obj(raw);
      const label = `Unknown(${str(d?.['cause']) ?? 'no cause recorded'})`;
      unknownAt(c, `coverage.files[${i}].diagnostics[${j}]`, d?.['at'], label, 'observation');
    });
    const status = str(row['status']) ?? 'not stated';
    if (status !== 'indexed') {
      const causes = strs(row['causes']).join(', ') || 'no cause recorded';
      gaps.push({ where: `coverage.files[${i}]`, path: row['path'], label: `CoverageGap(${status}: ${causes})` });
    }
  });
  for (const g of gaps) {
    if (typeof g.path !== 'string' || !c.hasOpen(g.path)) fileLevel(c, g.where, g.path, g.label, 'whole file');
  }
  return undefined;
}

/** Parses report text. A report with an unsupported schema yields one message and no findings. */
export function parseReport(text: string): Parsed {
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
      message: `Unsupported veryn report: found ${got}, this extension reads ${SUPPORTED_SCHEMAS.join(' and ')}.`,
    };
  }
  const c = new Collector();
  let problem: string | undefined;
  if (schema === 'veryn.analysis/0') {
    problem = deep(c, root, '');
    if (!problem) {
      arr(obj(root['coverage'])?.['skipped_files']).forEach((raw, i) => {
        const s = obj(raw);
        const path = s?.['path'];
        if (typeof path === 'string' && c.hasOpen(path)) return;
        const label = `CoverageGap(skipped: ${str(s?.['reason']) ?? 'no reason recorded'})`;
        fileLevel(c, `coverage.skipped_files[${i}]`, path, label, 'whole file');
      });
    }
  } else {
    problem = project(c, root);
  }
  if (problem) return { ok: false, message: `The veryn report is malformed: ${problem}.` };
  c.finish();
  return { ok: true, schema, findings: c.findings, notes: c.notes };
}

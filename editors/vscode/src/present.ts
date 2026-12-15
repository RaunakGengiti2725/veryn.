// Decides how a finding is shown: where, how fresh, with which words. Pure.

import type { Finding } from './report';

/** Zero-based editor span. `start` and `end` count UTF-16 code units. */
export interface Span {
  line: number;
  start: number;
  end: number;
  /** False when the reported position cannot be found, or cannot be trusted, in the given text. */
  fits: boolean;
}

/** A source file as the editor shows it. */
export interface FileText {
  /** Editor lines: split at CR LF, LF and CR, without a leading byte order mark. */
  lines: string[];
  /** The file starts with a byte order mark, which the analyzer counts in line 1 and the editor hides. */
  bom: boolean;
  /**
   * Every line break is LF or CR LF. Only then do the analyzer's line numbers
   * equal the editor's in every language: the analyzer's JavaScript and
   * TypeScript front end also breaks lines at U+2028 and U+2029, C# at U+0085,
   * and some languages do not break at a lone CR.
   */
  plainBreaks: boolean;
}

export function fileText(text: string): FileText {
  const bom = text.startsWith('\uFEFF');
  const body = bom ? text.slice(1) : text;
  return { lines: body.split(/\r\n|\r|\n/), bom, plainBreaks: !/\r(?!\n)|[\u0085\u2028\u2029]/.test(body) };
}

/**
 * Converts a one-based UTF-8 byte column into a zero-based UTF-16 offset in
 * `line`. Returns undefined when the column lies beyond the end of the line.
 * A column inside a multi-byte character maps to the start of that character.
 */
export function utf16Offset(line: string, byteColumn: number): number | undefined {
  let bytes = 0;
  let units = 0;
  for (const ch of line) {
    const cp = ch.codePointAt(0) as number;
    const width = cp < 0x80 ? 1 : cp < 0x800 ? 2 : cp < 0x10000 ? 3 : 4;
    if (bytes + width >= byteColumn) return units;
    bytes += width;
    units += ch.length;
  }
  return bytes + 1 === byteColumn ? units : undefined;
}

/**
 * Places a finding in the text it was reported for. The report gives one
 * point, so the span runs from that point to the end of the line. `file` is
 * undefined when the file could not be read.
 */
export function spanOf(file: FileText | undefined, f: Finding): Span {
  if (!file) return { line: f.line - 1, start: 0, end: 0, fits: false };
  const { lines } = file;
  if (!f.located) return { line: 0, start: 0, end: (lines[0] ?? '').length, fits: true };
  const text = lines[f.line - 1];
  if (text === undefined || !file.plainBreaks) {
    // Line numbers cannot be trusted: show the nearest line whole and say the position is unverified.
    const near = Math.max(Math.min(f.line, lines.length) - 1, 0);
    return { line: near, start: 0, end: (lines[near] ?? '').length, fits: false };
  }
  // The byte order mark is three bytes of line 1 for the analyzer and absent for the editor.
  const column = file.bom && f.line === 1 ? Math.max(f.column - 3, 1) : f.column;
  const start = utf16Offset(text, column);
  if (start === undefined) return { line: f.line - 1, start: text.length, end: text.length, fits: false };
  return { line: f.line - 1, start, end: Math.max(start, text.trimEnd().length), fits: true };
}

export interface FileFacts {
  /** When the report was produced: its file time, or the start of the run that made it. */
  asOfMs: number;
  /** Modification time of the source file, or why there is none. */
  file: number | 'missing' | 'unreadable';
  /** The editor holds changes that are not on disk. */
  dirty: boolean;
  /** The reported position was found in the file. */
  fits: boolean;
  /** Set when the latest attempt to get a report failed and these are older results. */
  sourceProblem?: string;
}

/**
 * Says why a finding is stale, or returns undefined when nothing suggests the
 * file differs from what was analysed. A file exactly as new as the report is
 * stale: it may have been saved while the analysis ran.
 */
export function staleReason(f: FileFacts): string | undefined {
  if (f.sourceProblem) return f.sourceProblem;
  if (f.file === 'missing') return 'file is missing';
  if (f.file === 'unreadable') return 'file cannot be read';
  if (f.dirty) return 'unsaved edits';
  if (f.file >= f.asOfMs) return 'file changed after the analysis';
  if (!f.fits) return 'position not found in the file';
  return undefined;
}

export function severity(f: Finding): 'information' | 'warning' {
  return f.passing ? 'information' : 'warning';
}

/** Plain-text diagnostic message. Stale findings say so first. */
export function message(f: Finding, stale: string | undefined): string {
  const tail = f.passing ? '' : ' (not a pass)';
  return `${stale ? `[stale: ${stale}] ` : ''}veryn ${f.label}: ${f.subject}${tail}`;
}

/** Escapes every ASCII punctuation character so report text cannot form Markdown, links or HTML. */
export function escapeMarkdown(s: string): string {
  return s.replace(/[!-\/:-@\[-`{-~]/g, '\\$&');
}

export const FILE_TIME_CAUTION =
  'Freshness is judged by file times only. A file saved while the analysis ran can look fresh.';

/**
 * Markdown for the hover. Everything taken from the report is escaped.
 * `byFileTime` is set for results read from a report file.
 */
export function hoverMarkdown(f: Finding, stale: string | undefined, byFileTime: boolean): string {
  const out = [`**veryn** ${escapeMarkdown(f.label)}: ${escapeMarkdown(f.subject)}`];
  if (stale) out.push(`**Stale** (${escapeMarkdown(stale)}). This result may no longer hold.`);
  else if (byFileTime) out.push(FILE_TIME_CAUTION);
  if (!f.passing) out.push('This is not a pass.');
  out.push('**Evidence**');
  out.push(f.evidence.length ? f.evidence.map((e) => `- ${escapeMarkdown(e)}`).join('\n') : '- none recorded');
  out.push(`**Suggested fix** ${escapeMarkdown(f.fix)}`);
  if (f.id) out.push(`Obligation ${escapeMarkdown(f.id)}`);
  return out.join('\n\n');
}

export interface Status {
  /** Set while there is nothing to show; replaces the counts. */
  problem?: string;
  /** The problem is only that no report exists yet: no warning colour. */
  quiet?: boolean;
  running: boolean;
  findings: readonly Finding[];
  /** Number of files with at least one stale finding. */
  staleFiles: number;
  notes: readonly string[];
  /** Reasons why the findings do not cover everything. */
  incomplete: readonly string[];
  /** Results that are not passes and are not shown because of the size limit. */
  hiddenOpen: number;
  /** The results come from a report file, so freshness rests on file times. */
  byFileTime: boolean;
}

/** Status bar text and tooltip. `warn` asks for the warning colour. */
export function statusText(s: Status): { text: string; tooltip: string; warn: boolean } {
  const run = s.running ? ' (running)' : '';
  if (s.problem) {
    return { text: `veryn: ${s.quiet ? 'no report' : 'no result'}${run}`, tooltip: s.problem, warn: !s.quiet };
  }
  const unknown = s.findings.filter((f) => f.unknown).length;
  const passing = s.findings.filter((f) => f.passing).length;
  const open = s.findings.length - unknown - passing;
  const stale = s.staleFiles ? `STALE in ${s.staleFiles} file${s.staleFiles === 1 ? '' : 's'}, ` : '';
  const hidden = s.hiddenOpen ? ` (+${s.hiddenOpen} not shown)` : '';
  const partial = s.incomplete.length ? ', incomplete' : '';
  const source = s.byFileTime ? ' (report file, freshness by file time)' : '';
  return {
    text: `veryn: ${stale}${open} open, ${unknown} unknown${hidden}, ${passing} passing${partial}${source}${run}`,
    tooltip: [
      'Unknown and open results are not passes. An empty list does not mean the code passed.',
      ...(s.byFileTime ? [FILE_TIME_CAUTION] : []),
      ...s.incomplete.map((reason) => `Incomplete: ${reason}`),
      ...s.notes,
    ].join('\n'),
    warn: s.byFileTime || s.staleFiles > 0 || s.incomplete.length > 0 || open + unknown + s.hiddenOpen > 0,
  };
}

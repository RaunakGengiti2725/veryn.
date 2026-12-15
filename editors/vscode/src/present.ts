// Decides how a finding is shown: where, how fresh, with which words. Pure.

import type { Finding } from './report';

/** Zero-based editor span. `start` and `end` count UTF-16 code units. */
export interface Span {
  line: number;
  start: number;
  end: number;
  /** False when the reported position does not exist in the given text. */
  fits: boolean;
}

/** Splits text the way both the analyzer and the editor count lines. */
export function splitLines(text: string): string[] {
  return text.split(/\r\n|\r|\n/);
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
 * point, so the span runs from that point to the end of the line. `lines` is
 * undefined when the file could not be read.
 */
export function spanOf(lines: readonly string[] | undefined, f: Finding): Span {
  if (!lines) return { line: f.line - 1, start: 0, end: 0, fits: false };
  if (!f.located) return { line: 0, start: 0, end: (lines[0] ?? '').length, fits: true };
  const text = lines[f.line - 1];
  if (text === undefined) {
    const last = Math.max(lines.length - 1, 0);
    return { line: last, start: 0, end: (lines[last] ?? '').length, fits: false };
  }
  const end = text.trimEnd().length;
  const start = utf16Offset(text, f.column);
  if (start === undefined) return { line: f.line - 1, start: text.length, end: text.length, fits: false };
  return { line: f.line - 1, start, end: Math.max(start, end), fits: true };
}

export type Freshness = 'fresh' | 'edited' | 'changed' | 'missing' | 'misplaced';

export interface FileFacts {
  /** When the report was produced: its file time, or the start of the run that made it. */
  asOfMs: number;
  /** Modification time of the source file on disk; undefined when it does not exist. */
  fileMtimeMs: number | undefined;
  /** The editor holds changes that are not on disk. */
  dirty: boolean;
  /** The reported position exists in the file. */
  fits: boolean;
}

/** A finding is fresh only when nothing suggests the file differs from what was analysed. */
export function freshness(f: FileFacts): Freshness {
  if (f.fileMtimeMs === undefined) return 'missing';
  if (f.dirty) return 'edited';
  if (f.fileMtimeMs > f.asOfMs) return 'changed';
  if (!f.fits) return 'misplaced';
  return 'fresh';
}

const WHY: Record<Exclude<Freshness, 'fresh'>, string> = {
  edited: 'unsaved edits',
  changed: 'file changed after the analysis',
  missing: 'file is missing',
  misplaced: 'position not found in the file',
};

export function severity(f: Finding): 'information' | 'warning' {
  return f.passing ? 'information' : 'warning';
}

/** Plain-text diagnostic message. Stale findings say so first. */
export function message(f: Finding, fresh: Freshness): string {
  const stale = fresh === 'fresh' ? '' : `[stale: ${WHY[fresh]}] `;
  const tail = f.passing ? '' : ' (not a pass)';
  return `${stale}veryn ${f.label}: ${f.subject}${tail}`;
}

/** Escapes every ASCII punctuation character so report text cannot form Markdown, links or HTML. */
export function escapeMarkdown(s: string): string {
  return s.replace(/[!-\/:-@\[-`{-~]/g, '\\$&');
}

/** Markdown for the hover. Everything taken from the report is escaped. */
export function hoverMarkdown(f: Finding, fresh: Freshness): string {
  const out = [`**veryn** ${escapeMarkdown(f.label)}: ${escapeMarkdown(f.subject)}`];
  if (fresh !== 'fresh') out.push(`**Stale** (${WHY[fresh]}). This result may no longer hold.`);
  if (!f.passing) out.push('This is not a pass.');
  out.push('**Evidence**');
  out.push(f.evidence.length ? f.evidence.map((e) => `- ${escapeMarkdown(e)}`).join('\n') : '- none recorded');
  out.push(`**Suggested fix** ${escapeMarkdown(f.fix)}`);
  if (f.id) out.push(`Obligation ${escapeMarkdown(f.id)}`);
  return out.join('\n\n');
}

export interface Status {
  /** Set while there is no usable report; replaces the counts. */
  problem?: string;
  running: boolean;
  findings: readonly Finding[];
  /** Number of files with at least one stale finding. */
  staleFiles: number;
  notes: readonly string[];
}

/** Status bar text and tooltip. `warn` asks for the warning colour. */
export function statusText(s: Status): { text: string; tooltip: string; warn: boolean } {
  const run = s.running ? ' (running)' : '';
  if (s.problem) return { text: `veryn: no result${run}`, tooltip: s.problem, warn: true };
  const unknown = s.findings.filter((f) => f.unknown).length;
  const passing = s.findings.filter((f) => f.passing).length;
  const open = s.findings.length - unknown - passing;
  const stale = s.staleFiles ? `STALE in ${s.staleFiles} file${s.staleFiles === 1 ? '' : 's'}, ` : '';
  const partial = s.notes.length ? ', incomplete' : '';
  return {
    text: `veryn: ${stale}${open} open, ${unknown} unknown, ${passing} passing${partial}${run}`,
    tooltip: [
      'Unknown and open results are not passes. An empty list does not mean the code passed.',
      ...s.notes,
    ].join('\n'),
    warn: s.staleFiles > 0 || s.notes.length > 0 || open + unknown > 0,
  };
}

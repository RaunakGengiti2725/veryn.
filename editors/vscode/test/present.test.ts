import assert from 'node:assert/strict';
import * as fs from 'node:fs';
import * as path from 'node:path';
import { test } from 'node:test';
import { FILE_TIME_CAUTION, escapeMarkdown, fileText, hoverMarkdown, message, spanOf, staleReason, statusText, utf16Offset } from '../src/present';
import { parseReport } from '../src/report';
import type { Finding } from '../src/report';

const FIXTURES = path.join(__dirname, '../../test/fixtures');

function finding(over: Partial<Finding> = {}): Finding {
  return {
    path: 'a.ts',
    line: 1,
    column: 1,
    located: true,
    label: 'StaticCandidate',
    passing: false,
    unknown: false,
    subject: 'sink query',
    evidence: [],
    fix: 'none',
    ...over,
  };
}

test('byte columns become UTF-16 offsets', () => {
  assert.equal(utf16Offset('abc', 1), 0);
  assert.equal(utf16Offset('abc', 3), 2);
  assert.equal(utf16Offset('abc', 4), 3, 'just past the last character');
  assert.equal(utf16Offset('abc', 5), undefined);
  assert.equal(utf16Offset('', 1), 0);
  assert.equal(utf16Offset('', 2), undefined);
  // "é" is 2 bytes and 1 unit, "✓" 3 bytes and 1 unit, "😀" 4 bytes and 2 units.
  assert.equal(utf16Offset('é✓😀x', 3), 1);
  assert.equal(utf16Offset('é✓😀x', 6), 2);
  assert.equal(utf16Offset('é✓😀x', 10), 4);
  assert.equal(utf16Offset('é✓😀x', 7), 2, 'inside a character snaps to its start');
  assert.equal(utf16Offset('é✓😀x', 11), 5);
});

/** The one finding of a captured report, and the source file it was made from. */
function captured(name: string): { f: Finding; text: string } {
  const text = fs.readFileSync(path.join(FIXTURES, `${name}.workspace.ts.txt`), 'utf8');
  const parsed = parseReport(fs.readFileSync(path.join(FIXTURES, `${name}.deep.json`), 'utf8'));
  assert.ok(parsed.ok);
  const [f] = parsed.findings;
  assert.ok(f);
  return { f, text };
}

test('a real report column lands on the reported call after multi-byte text', () => {
  const { f, text } = captured('multibyte');
  assert.deepEqual([f.line, f.column], [6, 30]);
  const file = fileText(text);
  const span = spanOf(file, f);
  assert.deepEqual([span.line, span.start, span.fits], [5, 24, true]);
  const line = file.lines[5] ?? '';
  assert.ok(line.slice(span.start).startsWith('db.query('));
  assert.equal(span.end, line.length);
});

test('a real report on a file with a byte order mark: line 1 columns skip the mark', () => {
  const { f, text } = captured('bom');
  assert.ok(text.startsWith('\uFEFF'));
  const file = fileText(text);
  assert.equal(file.bom, true);
  const line = file.lines[0] ?? '';
  assert.ok(!line.startsWith('\uFEFF'), 'the editor does not show the mark');
  assert.deepEqual([f.line, f.column], [1, line.indexOf('db.query(') + 3 + 1]);
  const span = spanOf(file, f);
  assert.deepEqual([span.line, span.start, span.fits], [0, line.indexOf('db.query('), true]);
  // Without the mark the same column is taken as written; below line 1 the mark does not matter.
  assert.equal(spanOf(fileText('abc'), finding({ column: 2 })).start, 1);
  assert.equal(spanOf(fileText('\uFEFFabc'), finding({ column: 5 })).start, 1);
  assert.equal(spanOf(fileText('\uFEFFabc'), finding({ column: 2 })).start, 0);
  assert.equal(spanOf(fileText('\uFEFFabc\nabc'), finding({ line: 2, column: 2 })).start, 1);
});

test('a real report on a file with U+2028 and U+2029: the position is not trusted', () => {
  const { f, text } = captured('linesep');
  const file = fileText(text);
  // The analyzer counted the two separators as line breaks; the editor does not.
  const editorLine = file.lines.findIndex((l) => l.includes('db.query('));
  assert.deepEqual([f.line, editorLine + 1], [9, 7]);
  assert.equal(file.plainBreaks, false);
  const span = spanOf(file, f);
  assert.equal(span.fits, false);
  assert.equal(staleReason({ asOfMs: 2000, file: 1000, dirty: false, fits: span.fits }), 'position not found in the file');
  // A file-level finding needs no line numbers and stays placed.
  assert.equal(spanOf(file, { ...f, located: false }).fits, true);
});

test('only LF and CR LF count as plain line breaks', () => {
  for (const plain of ['', 'a', 'a\nb', 'a\r\nb\r\n', 'tab\tand\u000bvt\u000cff']) {
    assert.equal(fileText(plain).plainBreaks, true, JSON.stringify(plain));
  }
  for (const odd of ['a\rb', 'a\r', 'a\u2028b', 'a\u2029b', 'a\u0085b', 'a\r\n\rb']) {
    assert.equal(fileText(odd).plainBreaks, false, JSON.stringify(odd));
    assert.equal(spanOf(fileText(odd), finding()).fits, false);
  }
  assert.deepEqual(fileText('a\rb\r\nc\nd').lines, ['a', 'b', 'c', 'd']);
});

test('spans at the edges of a file', () => {
  const file = fileText('first\n\n  third  \r\nlast');
  assert.deepEqual(file.lines, ['first', '', '  third  ', 'last']);
  assert.deepEqual(spanOf(file, finding({ line: 1, column: 1 })), { line: 0, start: 0, end: 5, fits: true });
  assert.deepEqual(spanOf(file, finding({ line: 2, column: 1 })), { line: 1, start: 0, end: 0, fits: true });
  assert.deepEqual(spanOf(file, finding({ line: 3, column: 3 })), { line: 2, start: 2, end: 7, fits: true });
  assert.deepEqual(spanOf(file, finding({ line: 3, column: 9 })), { line: 2, start: 8, end: 8, fits: true });
  assert.deepEqual(spanOf(file, finding({ line: 4, column: 5 })), { line: 3, start: 4, end: 4, fits: true });
  assert.deepEqual(spanOf(file, finding({ line: 4, column: 6 })), { line: 3, start: 4, end: 4, fits: false });
  assert.deepEqual(spanOf(file, finding({ line: 5, column: 1 })), { line: 3, start: 0, end: 4, fits: false });
  assert.deepEqual(spanOf(file, finding({ line: 9, column: 9, located: false })), { line: 0, start: 0, end: 5, fits: true });
  assert.deepEqual(spanOf(fileText(''), finding()), { line: 0, start: 0, end: 0, fits: true });
  assert.deepEqual(spanOf(undefined, finding({ line: 7 })), { line: 6, start: 0, end: 0, fits: false });
});

test('staleness follows edits, saves, new reports and deletions', () => {
  const base = { asOfMs: 1000, file: 900 as number | 'missing' | 'unreadable', dirty: false, fits: true };
  assert.equal(staleReason(base), undefined);
  assert.equal(staleReason({ ...base, file: 999.999 }), undefined);
  // A file exactly as new as the report may have been saved while the analysis ran.
  assert.equal(staleReason({ ...base, file: 1000 }), 'file changed after the analysis');
  // Typing in the editor, then undoing back to the saved text.
  assert.equal(staleReason({ ...base, dirty: true }), 'unsaved edits');
  assert.equal(staleReason({ ...base, dirty: false }), undefined);
  // Saving moves the file past the report.
  assert.equal(staleReason({ ...base, file: 1500 }), 'file changed after the analysis');
  // A report made after the save is fresh again; an older one is not.
  assert.equal(staleReason({ ...base, asOfMs: 1600, file: 1500 }), undefined);
  assert.equal(staleReason({ ...base, asOfMs: 1400, file: 1500 }), 'file changed after the analysis');
  assert.equal(staleReason({ ...base, file: 'missing' }), 'file is missing');
  assert.equal(staleReason({ ...base, file: 'missing', dirty: true }), 'file is missing');
  assert.equal(staleReason({ ...base, file: 'unreadable' }), 'file cannot be read');
  assert.equal(staleReason({ ...base, fits: false }), 'position not found in the file');
  // A failed attempt to get a newer report outranks every other reason.
  assert.equal(staleReason({ ...base, sourceProblem: 'analysis failed' }), 'analysis failed');
  assert.equal(staleReason({ ...base, file: 'missing', sourceProblem: 'report unreadable' }), 'report unreadable');
});

test('messages mark stale results and never call a non-pass a pass', () => {
  assert.equal(message(finding(), undefined), 'veryn StaticCandidate: sink query (not a pass)');
  assert.equal(message(finding({ label: 'Unknown(ParseError)', unknown: true }), undefined), 'veryn Unknown(ParseError): sink query (not a pass)');
  assert.equal(message(finding({ label: 'EstablishedUnderModel', passing: true }), undefined), 'veryn EstablishedUnderModel: sink query');
  assert.equal(message(finding(), 'unsaved edits'), '[stale: unsaved edits] veryn StaticCandidate: sink query (not a pass)');
});

/** True when every ASCII punctuation character in `s` follows a backslash. */
function fullyEscaped(s: string): boolean {
  return !/[!-\/:-@\[-`{-~]/.test(s.replace(/\\[!-\/:-@\[-`{-~]/g, ''));
}

test('report text cannot form Markdown, links or HTML in the hover', () => {
  const hostile = '[run](command:workbench.action.terminal.new) <img src=x onerror=1> http://evil.example `code` **b** &amp; | # ~';
  assert.ok(fullyEscaped(escapeMarkdown(hostile)));
  assert.equal(escapeMarkdown('a_b (c)'), 'a\\_b \\(c\\)');
  const text = hoverMarkdown(
    finding({ label: hostile, subject: hostile, evidence: [hostile, hostile], fix: hostile, id: hostile }),
    hostile,
    true,
  );
  assert.equal(text.split(escapeMarkdown(hostile)).length - 1, 7);
  const unescaped = text.replace(/\\[!-\/:-@\[-`{-~]/g, '');
  for (const forbidden of ['<', '[', ']', '`', '&', '|', '#', '/', '~']) assert.ok(!unescaped.includes(forbidden), forbidden);
});

test('the hover gives evidence, advice, the stale state and the file-time caution', () => {
  const f = finding({ evidence: ['requires Allowed', 'near miss'], fix: 'Check Allowed', id: 'b3:00' });
  const fresh = hoverMarkdown(f, undefined, false);
  assert.ok(fresh.includes('- requires Allowed\n- near miss'));
  assert.ok(fresh.includes('**Suggested fix** Check Allowed'));
  assert.ok(fresh.includes('This is not a pass.'));
  assert.ok(!fresh.includes('Stale') && !fresh.includes(FILE_TIME_CAUTION));
  assert.ok(hoverMarkdown(f, undefined, true).includes(FILE_TIME_CAUTION));
  assert.ok(hoverMarkdown(f, 'file changed after the analysis', true).includes('**Stale** (file changed after the analysis)'));
  const pass = hoverMarkdown(finding({ passing: true, label: 'EstablishedUnderModel' }), undefined, false);
  assert.ok(!pass.includes('not a pass'));
  assert.ok(pass.includes('- none recorded'));
});

test('the status bar counts unknowns apart and shows stale, incomplete, hidden and problem states', () => {
  const list = [
    finding(),
    finding({ label: 'Unknown(Timeout)', unknown: true }),
    finding({ label: 'EstablishedUnderModel', passing: true }),
  ];
  const base = { running: false, findings: list, staleFiles: 0, notes: [], incomplete: [], hiddenOpen: 0, byFileTime: false };
  assert.equal(statusText(base).text, 'veryn: 1 open, 1 unknown, 1 passing');
  assert.equal(statusText(base).warn, true);
  assert.equal(statusText({ ...base, staleFiles: 2 }).text, 'veryn: STALE in 2 files, 1 open, 1 unknown, 1 passing');
  assert.equal(statusText({ ...base, staleFiles: 1, running: true }).text, 'veryn: STALE in 1 file, 1 open, 1 unknown, 1 passing (running)');

  const onlyPass = { ...base, findings: [list[2] as Finding] };
  assert.deepEqual([statusText(onlyPass).text, statusText(onlyPass).warn], ['veryn: 0 open, 0 unknown, 1 passing', false]);
  // A note alone is information; a gap is not.
  assert.equal(statusText({ ...onlyPass, notes: ['2 non-source files were not analysed'] }).warn, false);
  const gap = statusText({ ...onlyPass, incomplete: ['Refused obligations[0]: absolute path'], notes: ['a note'] });
  assert.deepEqual([gap.text, gap.warn], ['veryn: 0 open, 0 unknown, 1 passing, incomplete', true]);
  assert.ok(gap.tooltip.includes('Incomplete: Refused obligations[0]: absolute path\na note'));

  // Results cut by the size limit never read as "0 open".
  const hidden = statusText({ ...onlyPass, hiddenOpen: 12, incomplete: ['12 results that are not passes are not shown'] });
  assert.deepEqual([hidden.text, hidden.warn], ['veryn: 0 open, 0 unknown (+12 not shown), 1 passing, incomplete', true]);
  assert.equal(statusText({ ...onlyPass, hiddenOpen: 1 }).warn, true);

  const byFile = statusText({ ...onlyPass, byFileTime: true });
  assert.deepEqual([byFile.text, byFile.warn], ['veryn: 0 open, 0 unknown, 1 passing (report file, freshness by file time)', true]);
  assert.ok(byFile.tooltip.includes(FILE_TIME_CAUTION));

  assert.deepEqual(statusText({ ...base, problem: 'Unsupported veryn report' }), { text: 'veryn: no result', tooltip: 'Unsupported veryn report', warn: true });
  assert.deepEqual(statusText({ ...base, problem: 'No veryn report file found.', quiet: true }), { text: 'veryn: no report', tooltip: 'No veryn report file found.', warn: false });
});

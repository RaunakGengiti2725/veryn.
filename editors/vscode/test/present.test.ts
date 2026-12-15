import assert from 'node:assert/strict';
import * as fs from 'node:fs';
import * as path from 'node:path';
import { test } from 'node:test';
import { escapeMarkdown, freshness, hoverMarkdown, message, spanOf, splitLines, statusText, utf16Offset } from '../src/present';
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

test('a real report column lands on the reported call after multi-byte text', () => {
  const lines = splitLines(fs.readFileSync(path.join(FIXTURES, 'multibyte.workspace.ts.txt'), 'utf8'));
  const parsed = parseReport(fs.readFileSync(path.join(FIXTURES, 'multibyte.deep.json'), 'utf8'));
  assert.ok(parsed.ok);
  const [f] = parsed.findings;
  assert.ok(f);
  assert.deepEqual([f.line, f.column], [6, 30]);
  const span = spanOf(lines, f);
  assert.deepEqual([span.line, span.start, span.fits], [5, 24, true]);
  const text = lines[5] ?? '';
  assert.ok(text.slice(span.start).startsWith('db.query('));
  assert.equal(span.end, text.length);
});

test('spans at the edges of a file', () => {
  const lines = splitLines('first\n\n  third  \r\nlast');
  assert.deepEqual(lines, ['first', '', '  third  ', 'last']);
  assert.deepEqual(splitLines('a\rb\r\nc'), ['a', 'b', 'c']);
  assert.deepEqual(spanOf(lines, finding({ line: 1, column: 1 })), { line: 0, start: 0, end: 5, fits: true });
  assert.deepEqual(spanOf(lines, finding({ line: 2, column: 1 })), { line: 1, start: 0, end: 0, fits: true });
  assert.deepEqual(spanOf(lines, finding({ line: 3, column: 3 })), { line: 2, start: 2, end: 7, fits: true });
  assert.deepEqual(spanOf(lines, finding({ line: 3, column: 9 })), { line: 2, start: 8, end: 8, fits: true });
  assert.deepEqual(spanOf(lines, finding({ line: 4, column: 5 })), { line: 3, start: 4, end: 4, fits: true });
  assert.deepEqual(spanOf(lines, finding({ line: 4, column: 6 })), { line: 3, start: 4, end: 4, fits: false });
  assert.deepEqual(spanOf(lines, finding({ line: 5, column: 1 })), { line: 3, start: 0, end: 4, fits: false });
  assert.deepEqual(spanOf(lines, finding({ line: 9, column: 9, located: false })), { line: 0, start: 0, end: 5, fits: true });
  assert.deepEqual(spanOf([''], finding()), { line: 0, start: 0, end: 0, fits: true });
  assert.deepEqual(spanOf(undefined, finding({ line: 7 })), { line: 6, start: 0, end: 0, fits: false });
});

test('staleness follows edits, saves, new reports and deletions', () => {
  const base = { asOfMs: 1000, fileMtimeMs: 900, dirty: false, fits: true };
  assert.equal(freshness(base), 'fresh');
  assert.equal(freshness({ ...base, fileMtimeMs: 1000 }), 'fresh');
  // Typing in the editor.
  assert.equal(freshness({ ...base, dirty: true }), 'edited');
  // Undo back to the saved text.
  assert.equal(freshness({ ...base, dirty: false }), 'fresh');
  // Saving moves the file past the report.
  assert.equal(freshness({ ...base, fileMtimeMs: 1500 }), 'changed');
  // A report made after the save is fresh again; an older one is not.
  assert.equal(freshness({ ...base, asOfMs: 1600, fileMtimeMs: 1500 }), 'fresh');
  assert.equal(freshness({ ...base, asOfMs: 1400, fileMtimeMs: 1500 }), 'changed');
  assert.equal(freshness({ ...base, fileMtimeMs: undefined }), 'missing');
  assert.equal(freshness({ ...base, fileMtimeMs: undefined, dirty: true }), 'missing');
  assert.equal(freshness({ ...base, fits: false }), 'misplaced');
});

test('messages mark stale results and never call a non-pass a pass', () => {
  assert.equal(message(finding(), 'fresh'), 'veryn StaticCandidate: sink query (not a pass)');
  assert.equal(message(finding({ label: 'Unknown(ParseError)', unknown: true }), 'fresh'), 'veryn Unknown(ParseError): sink query (not a pass)');
  assert.equal(message(finding({ label: 'EstablishedUnderModel', passing: true }), 'fresh'), 'veryn EstablishedUnderModel: sink query');
  for (const state of ['edited', 'changed', 'missing', 'misplaced'] as const) {
    assert.match(message(finding(), state), /^\[stale: [a-z ]+\] veryn StaticCandidate/);
  }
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
    'edited',
  );
  assert.equal(text.split(escapeMarkdown(hostile)).length - 1, 6);
  const unescaped = text.replace(/\\[!-\/:-@\[-`{-~]/g, '');
  for (const forbidden of ['<', '[', ']', '`', '&', '|', '#', '/', '~']) assert.ok(!unescaped.includes(forbidden), forbidden);
});

test('the hover gives evidence, advice and the stale state', () => {
  const f = finding({ evidence: ['requires Allowed', 'near miss'], fix: 'Check Allowed', id: 'b3:00' });
  const fresh = hoverMarkdown(f, 'fresh');
  assert.ok(fresh.includes('- requires Allowed\n- near miss'));
  assert.ok(fresh.includes('**Suggested fix** Check Allowed'));
  assert.ok(fresh.includes('This is not a pass.'));
  assert.ok(!fresh.includes('Stale'));
  assert.ok(hoverMarkdown(f, 'changed').includes('**Stale** (file changed after the analysis)'));
  const pass = hoverMarkdown(finding({ passing: true, label: 'EstablishedUnderModel' }), 'fresh');
  assert.ok(!pass.includes('not a pass'));
  assert.ok(pass.includes('- none recorded'));
});

test('the status bar counts unknowns apart and shows stale and problem states', () => {
  const list = [
    finding(),
    finding({ label: 'Unknown(Timeout)', unknown: true }),
    finding({ label: 'EstablishedUnderModel', passing: true }),
  ];
  const base = { running: false, findings: list, staleFiles: 0, notes: [] };
  assert.equal(statusText(base).text, 'veryn: 1 open, 1 unknown, 1 passing');
  assert.equal(statusText(base).warn, true);
  assert.equal(statusText({ ...base, staleFiles: 2 }).text, 'veryn: STALE in 2 files, 1 open, 1 unknown, 1 passing');
  assert.equal(statusText({ ...base, staleFiles: 1, running: true }).text, 'veryn: STALE in 1 file, 1 open, 1 unknown, 1 passing (running)');
  const clean = statusText({ ...base, findings: [list[2] as Finding] });
  assert.deepEqual([clean.text, clean.warn], ['veryn: 0 open, 0 unknown, 1 passing', false]);
  const noted = statusText({ ...base, findings: [], notes: ['Refused obligations[0]: absolute path'] });
  assert.deepEqual([noted.text, noted.warn], ['veryn: 0 open, 0 unknown, 0 passing, incomplete', true]);
  assert.ok(noted.tooltip.includes('Refused obligations[0]: absolute path'));
  const bad = statusText({ ...base, problem: 'Unsupported veryn report' });
  assert.deepEqual(bad, { text: 'veryn: no result', tooltip: 'Unsupported veryn report', warn: true });
});

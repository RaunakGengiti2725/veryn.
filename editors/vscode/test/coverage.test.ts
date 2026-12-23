// Nothing that was not analysed may look analysed, and no cap may hide a non-pass.
import assert from 'node:assert/strict';
import * as fs from 'node:fs';
import * as path from 'node:path';
import { test } from 'node:test';
import { MAX_FINDINGS, MAX_REPORT_BYTES, parseReport, pathProblem } from '../src/report';
import type { Parsed } from '../src/report';

const FIXTURES = path.join(__dirname, '../../test/fixtures');

type Good = Extract<Parsed, { ok: true }>;

function parse(report: unknown, ignore?: string): Good {
  const parsed = parseReport(JSON.stringify(report), ignore);
  assert.ok(parsed.ok, parsed.ok ? '' : parsed.message);
  return parsed;
}
const brief = (p: Good): string[] => p.findings.map((f) => `${f.path}:${f.line}:${f.column} ${f.label}${f.passing ? ' pass' : ''}`);
const gaps = (p: Good): string[] => p.incomplete;

const obligation = (at: string, state: unknown): unknown => ({ id: `b3:${at}`, site: { kind: 'sink', callee_hint: 'query', at }, state, evidence: [], taints: [] });
const PASS = { Resolved: 'EstablishedUnderModel' };
const key = (repo_path: string, qualified_symbol: string): unknown => ({ repo_path, qualified_symbol, disambiguator: 0 });
const deep = (parts: Record<string, unknown> = {}): Record<string, unknown> => ({
  schema: 'veryn.analysis/0',
  obligations: [],
  unknowns: [],
  functions: [],
  ...parts,
  coverage: { files: ['a.ts'], skipped_files: [], excluded_dirs: [], unmodeled_sinks: [], unknown_functions: [], ...(parts['coverage'] as object) },
});
const complete = { matching_available: true, enumeration_complete: true, lower_bound: false, files: [], unanalyzed_sink_sites: 0, excluded_dirs: [], non_source: {} };
const project = (parts: Record<string, unknown> = {}): Record<string, unknown> => ({
  schema: 'veryn.analysis/1',
  policy_status: 'loaded',
  analysis: { ...deep(), schema: undefined },
  syntax_sinks: [],
  syntax_guards: [],
  ...parts,
  coverage: { ...complete, ...(parts['coverage'] as object) },
});

test('a complete report has no gaps', () => {
  for (const p of [parse(deep()), parse(project())]) {
    assert.deepEqual([brief(p), gaps(p), p.notes], [[], [], []]);
  }
});

test('when the cap is reached passes are dropped first and hidden non-passes are counted', () => {
  const passes = Array.from({ length: MAX_FINDINGS }, (_, i) => obligation(`a.ts:${i + 1}:1`, PASS));
  const open = Array.from({ length: 10 }, (_, i) => obligation(`b.ts:${i + 1}:1`, 'Unresolved'));
  const p = parse(deep({ obligations: [...passes, ...open] }));
  assert.equal(p.findings.length, MAX_FINDINGS);
  assert.equal(p.findings.filter((f) => !f.passing).length, 10);
  assert.deepEqual(p.hidden, { open: 0, passing: 10 });
  assert.equal(brief(p)[0], 'a.ts:1:1 EstablishedUnderModel pass', 'report order is kept');

  const many = Array.from({ length: MAX_FINDINGS + 3 }, (_, i) => obligation(`b.ts:${i + 1}:1`, 'Unresolved'));
  const q = parse(deep({ obligations: [...passes.slice(0, 5), ...many] }));
  assert.equal(q.findings.length, MAX_FINDINGS);
  assert.ok(q.findings.every((f) => !f.passing));
  assert.deepEqual(q.hidden, { open: 3, passing: 5 });
  assert.ok(gaps(q).some((g) => /3 results that are not passes/.test(g)));

  const exact = parse(deep({ obligations: many.slice(0, MAX_FINDINGS) }));
  assert.deepEqual([exact.findings.length, exact.hidden, gaps(exact)], [MAX_FINDINGS, { open: 0, passing: 0 }, []]);
});

test('deep coverage: unmodeled sinks, function gaps, excluded directories, skipped files', () => {
  const p = parse(
    deep({
      obligations: [obligation('pass.ts:3:1', PASS)],
      functions: [
        { key: key('a.ts', 'f'), coverage: 'Complete' },
        { key: key('a.ts', 'g'), coverage: 'Partial' },
        { key: key('b.ts', 'h'), coverage: 'Unknown' },
        { key: key('../x.ts', 'i'), coverage: 'Partial' },
      ],
      coverage: {
        unmodeled_sinks: [{ site: { kind: 'sink', callee_hint: 'query' }, at: 'a.ts:4:9' }],
        unknown_functions: [key('b.ts', 'h'), key('c.ts', 'k')],
        excluded_dirs: ['node_modules', 'vendor'],
        skipped_files: [
          { path: 'big.ts', reason: 'too_large' },
          { path: 'pass.ts', reason: 'symlink' },
        ],
      },
    }),
  );
  assert.deepEqual(brief(p), [
    'pass.ts:3:1 EstablishedUnderModel pass',
    'a.ts:4:9 UnmodeledSink',
    'a.ts:1:1 CoverageGap(functions not fully analysed: g (Partial))',
    'b.ts:1:1 CoverageGap(functions not fully analysed: h (Unknown))',
    'c.ts:1:1 CoverageGap(functions not fully analysed: k (Unknown))',
    'big.ts:1:1 CoverageGap(skipped: too_large)',
    'pass.ts:1:1 CoverageGap(skipped: symlink)',
  ]);
  assert.ok(gaps(p).includes('Excluded directories were not analysed: node_modules, vendor'));
  assert.ok(gaps(p).some((g) => g.startsWith('Refused functions[3]')));
});

test('a deep report that lists no analysed files is not complete', () => {
  const p = parse({ schema: 'veryn.analysis/0', obligations: [], unknowns: [], coverage: {} });
  assert.deepEqual(gaps(p), ['The report lists no analysed files']);
});

test('project coverage: lower bound, no policy, unanalysed sinks, excluded directories', () => {
  const p = parse(
    project({
      coverage: {
        matching_available: false,
        enumeration_complete: false,
        lower_bound: true,
        unanalyzed_sink_sites: 4,
        excluded_dirs: ['dist'],
        files: [
          { path: 'a.go', status: 'indexed', causes: [], diagnostics: [], unanalyzed_sink_sites: 2 },
          { path: 'b.ts', status: 'skipped', causes: ['too_large'], diagnostics: [] },
        ],
      },
    }),
  );
  assert.deepEqual(brief(p), ['a.go:1:1 CoverageGap(2 sink sites not analysed)', 'b.ts:1:1 CoverageGap(skipped: too_large)']);
  assert.deepEqual(gaps(p), [
    'Counts are a lower bound: the list of files and sinks is not complete',
    'No policy was available, so calls were not matched against requirements',
    '4 sink sites were not analysed',
    'Excluded directories were not analysed: dist',
  ]);
});

test('a project report with an empty or missing coverage section is not complete', () => {
  for (const coverage of [{}, undefined, null, 5]) {
    const p = parse({ schema: 'veryn.analysis/1', analysis: { obligations: [], unknowns: [], coverage: {} }, coverage });
    assert.deepEqual(gaps(p), [
      'Counts are a lower bound: the list of files and sinks is not complete',
      'No policy was available, so calls were not matched against requirements',
      'The number of sink sites that were not analysed is not stated',
    ]);
  }
});

test('files skipped by the deep analysis inside a project report are gaps unless the shared route covered them', () => {
  const inner = (skipped: unknown[]): unknown => ({ obligations: [], unknowns: [], functions: [], coverage: { files: [], skipped_files: skipped } });
  const p = parse(
    project({
      analysis: inner([
        { path: 'a.py', reason: 'unsupported_language' },
        { path: 'b.rb', reason: 'unsupported_language' },
      ]),
      shared: {
        'a.py': { grammar: 'python', report: inner([{ path: 'c.py', reason: 'too_large' }]), unmatched: [], failure: null },
      },
    }),
  );
  assert.deepEqual(brief(p), ['b.rb:1:1 CoverageGap(skipped: unsupported_language)', 'c.py:1:1 CoverageGap(skipped: too_large)']);
});

test('unknown-language and non-source files are counted once, not flagged one by one', () => {
  const row = (p: string): unknown => ({ path: p, status: 'skipped', causes: ['unknown_language'], diagnostics: [] });
  const p = parse(
    project({
      analysis: { obligations: [], unknowns: [], functions: [], coverage: { files: [], skipped_files: [{ path: 'policy.toml', reason: 'unsupported_language' }] } },
      syntax_guards: [{}, {}, {}],
      coverage: { files: [row('policy.toml'), row('data.json'), row('veryn-report.json')], non_source: { 'README.md': 'documentation', 'expected.json': 'oracle' } },
    }),
    'veryn-report.json',
  );
  assert.deepEqual(brief(p), []);
  assert.deepEqual(gaps(p), []);
  assert.deepEqual(p.notes, [
    '3 guard calls seen by syntax only: not a proof of anything',
    '2 files of unknown language were skipped: policy.toml, data.json',
    '2 non-source files were not analysed',
  ]);
});

test('the report file itself is never reported', () => {
  const p = parse(deep({ unknowns: [{ path: 'out/report.json', cause: 'ParseError', at: null }], coverage: { skipped_files: [{ path: 'out/report.json', reason: 'too_large' }] } }), 'out/report.json');
  assert.deepEqual(brief(p), []);
});

test('a passing finding does not hide a coverage gap in the same file, a non-pass does', () => {
  const rows = [
    { path: 'a.ts', status: 'partial', causes: ['DefinitionSpanGap'], diagnostics: [] },
    { path: 'b.ts', status: 'partial', causes: ['DynamicCall'], diagnostics: [] },
  ];
  const analysis = { obligations: [obligation('a.ts:2:1', PASS), obligation('b.ts:2:1', 'Unresolved')], unknowns: [], functions: [], coverage: { files: [] } };
  assert.deepEqual(brief(parse(project({ analysis, coverage: { files: rows } }))), [
    'a.ts:2:1 EstablishedUnderModel pass',
    'b.ts:2:1 Unresolved',
    'a.ts:1:1 CoverageGap(partial: DefinitionSpanGap)',
  ]);
});

test('a file-level and a located entry are both kept, and exact repeats are counted', () => {
  const p = parse(
    deep({
      unknowns: [
        { path: 'a.ts', cause: 'ParseError', function: null, at: null },
        { path: 'a.ts', cause: 'ParseError', function: null, at: 'a.ts:1:1' },
        { path: 'a.ts', cause: 'ParseError', function: null, at: 'a.ts:1:1' },
      ],
    }),
  );
  assert.deepEqual(p.findings.map((f) => f.located), [false, true]);
  assert.deepEqual(p.notes, ['1 repeated entry was merged']);
});

test('a malformed obligation is refused with a note, not dropped', () => {
  const p = parse(deep({ obligations: [5, { site: 5 }, obligation('a.ts:1:1', 'Unresolved')] }));
  assert.deepEqual(brief(p), ['a.ts:1:1 Unresolved']);
  assert.deepEqual(gaps(p), ['Refused obligations[0]: not an obligation', 'Refused obligations[1]: not an obligation']);
});

test('the last two numbers of a position are the line and column, whatever the path holds', () => {
  const p = parse(deep({ obligations: [obligation('src/a:1:2.ts:3:4', 'Unresolved')] }));
  assert.deepEqual(brief(p), ['src/a:1:2.ts:3:4 Unresolved']);
});

test('a colon after one letter is a drive prefix on Windows only', () => {
  assert.equal(pathProblem('a:b.ts', false), undefined);
  assert.equal(pathProblem('a:b.ts', true), 'absolute path');
  assert.equal(pathProblem('C:/x.ts', true), 'absolute path');
  assert.equal(pathProblem('/x.ts', false), 'absolute path');
});

test('text over the size limit is refused for its size', () => {
  const big = `{"schema":"veryn.analysis/0","obligations":[],"unknowns":[],"coverage":{},"pad":"${'x'.repeat(MAX_REPORT_BYTES)}"}`;
  const parsed = parseReport(big);
  assert.deepEqual(parsed, { ok: false, message: 'The veryn report is too large to read.' });
});

test('a deeply nested value in a report does not throw', () => {
  const nested = `${'{"a":'.repeat(20000)}{}${'}'.repeat(20000)}`;
  const text = JSON.stringify(deep({ obligations: [{ ...(obligation('a.ts:1:1', PASS) as object), evidence: [{ class: 'x', checker: 'y', bounds: '@@' }] }] })).replace('"@@"', nested);
  const parsed = parseReport(text);
  assert.equal(typeof parsed.ok, 'boolean');
});

test('real reports: coverage notes from the captured fixtures', () => {
  const read = (name: string): unknown => JSON.parse(fs.readFileSync(path.join(FIXTURES, name), 'utf8'));
  const cp01 = parse(read('cp01_workspace_family.project.json'));
  assert.deepEqual(gaps(cp01), ['Counts are a lower bound: the list of files and sinks is not complete', '1 sink site was not analysed']);
  assert.deepEqual(cp01.notes, ['3 non-source files were not analysed']);
  assert.ok(brief(cp01).includes('src/workspace.ts:1:1 CoverageGap(functions not fully analysed: renameDynamic (Partial))'));
  const mixed = parse(read('mixed.project.json'));
  assert.ok(mixed.notes.includes('1 file of unknown language was skipped: workflow.unknown'));
  assert.ok(mixed.notes.some((n) => /guard calls seen by syntax only/.test(n)));
  assert.ok(!brief(mixed).some((l) => l.startsWith('policy.toml') || l.startsWith('workflow.unknown')));
});

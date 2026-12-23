import assert from 'node:assert/strict';
import * as fs from 'node:fs';
import * as path from 'node:path';
import { test } from 'node:test';
import { severity } from '../src/present';
import { MAX_FINDINGS, MAX_REPORT_BYTES, clean, parseReport, pathProblem, verdict } from '../src/report';
import type { Finding } from '../src/report';

const FIXTURES = path.join(__dirname, '../../test/fixtures');
const read = (name: string): string => fs.readFileSync(path.join(FIXTURES, name), 'utf8');

function findings(text: string): Finding[] {
  const parsed = parseReport(text);
  assert.ok(parsed.ok, parsed.ok ? '' : parsed.message);
  return parsed.findings;
}

const brief = (list: Finding[]): string[] =>
  list.map((f) => `${f.path}:${f.line}:${f.column} ${f.label}${f.passing ? ' pass' : ''}${f.unknown ? ' unknown' : ''}`);

/** A minimal deep report around the given parts. */
function deep(parts: Record<string, unknown>): string {
  return JSON.stringify({
    schema: 'veryn.analysis/0',
    obligations: [],
    unknowns: [],
    coverage: {},
    ...parts,
  });
}

const obligation = (at: unknown, state: unknown, extra: Record<string, unknown> = {}): unknown => ({
  id: 'b3:00',
  requirement: { pred: 'Allowed', principal: 'user#0', action: 'update', resource: 'ws#0' },
  site: { kind: 'sink', callee_hint: 'query', ordinal: 0, at },
  state,
  evidence: [],
  taints: [],
  ...extra,
});

test('real deep report: a static candidate with evidence and advice', () => {
  const [f, ...rest] = findings(read('multibyte.deep.json'));
  assert.equal(rest.length, 0);
  assert.ok(f);
  assert.deepEqual(brief([f]), ['src/workspace.ts:6:30 StaticCandidate']);
  assert.equal(f.subject, 'sink query');
  assert.match(f.id ?? '', /^b3:[0-9a-f]{64}$/);
  assert.match(f.fix, /^Check Allowed for action update by user#0 on /);
  assert.ok(f.evidence.some((e) => e.startsWith('requires Allowed for action update')));
  assert.ok(f.evidence.some((e) => e.startsWith('StaticCandidate from checker perm-dataflow/0')));
  assert.ok(f.evidence.some((e) => e.startsWith('path step at src/workspace.ts:6:30')));
});

test('real project report: pass, candidate and unknowns are all kept apart', () => {
  const list = findings(read('cp01_workspace_family.project.json'));
  assert.deepEqual(brief(list), [
    'src/workspace.ts:27:9 Unknown(DynamicCall) unknown',
    'src/workspace.ts:12:9 EstablishedUnderModel pass',
    'src/workspace.ts:20:9 StaticCandidate',
    'src/workspace.ts:26:9 Unknown(DynamicCall) unknown',
    'src/workspace.ts:1:1 CoverageGap(functions not fully analysed: renameDynamic (Partial)) unknown',
  ]);
  const candidate = list[2] as Finding;
  assert.ok(candidate.evidence.includes('near miss: guard requireWorkspaceAdmin at src/workspace.ts:19:9 covers ws#0'));
  assert.ok((list[0] as Finding).evidence.includes('uncertainty DynamicCall reached from src/workspace.ts:26:9'));
  assert.match((list[0] as Finding).fix, /^None: Unknown is not a pass/);
  assert.match((list[1] as Finding).fix, /^None needed/);
});

test('real mixed-language report: syntax sinks and unmatched calls are Unknown with a reason', () => {
  const list = findings(read('mixed.project.json'));
  const lines = brief(list);
  assert.ok(lines.includes('workflow.py:4:5 Unknown(UnsupportedResolution) unknown'));
  assert.ok(lines.includes('Workflow.cs:5:9 Unknown(UnsupportedLanguage) unknown'));
  assert.equal(lines.filter((l) => l.includes('Unknown(UnsupportedLanguage)')).length, 6);
  assert.ok(list.every((f) => !f.passing && f.unknown));
});

test('real reports: a file-level unknown is kept and not repeated', () => {
  const [only, ...rest] = findings(read('u_parse_error_fatal.deep.json'));
  assert.equal(rest.length, 0);
  assert.deepEqual(
    [only?.path, only?.label, only?.located, only?.unknown, only?.passing],
    ['src/workspace.ts', 'Unknown(ParseError)', false, true, false],
  );
  // The project report names the file and also gives a position: both are kept.
  const both = findings(read('u_parse_error_fatal.project.json'));
  assert.deepEqual(brief(both), ['src/workspace.ts:1:1 Unknown(ParseError) unknown', 'src/workspace.ts:1:1 Unknown(ParseError) unknown']);
  assert.deepEqual(both.map((f) => f.located), [false, true]);
});

test('real reports: a partly covered file and a shared-route finding are shown', () => {
  assert.deepEqual(brief(findings(read('f03_alt_branch_join.project.json'))), [
    'src/workspace.ts:9:9 EstablishedUnderModel pass',
    'src/db.ts:1:1 CoverageGap(partial: DefinitionSpanGap) unknown',
  ]);
  assert.deepEqual(brief(findings(read('route_promote_f01_py.project.json'))), [
    'src/workspace.py:7:11 StaticCandidate',
  ]);
});

test('every state maps to one label and severity; only two classes pass', () => {
  const cases: [unknown, string, boolean, boolean][] = [
    [{ Resolved: 'EstablishedUnderModel' }, 'EstablishedUnderModel', true, false],
    [{ Resolved: 'BoundedCheckCompleted' }, 'BoundedCheckCompleted', true, false],
    [{ Resolved: 'StaticCandidate' }, 'StaticCandidate', false, false],
    [{ Resolved: 'ReproducedViolation' }, 'ReproducedViolation', false, false],
    [{ Resolved: 'ReproducedRegression' }, 'ReproducedRegression', false, false],
    ['Unresolved', 'Unresolved', false, false],
    [{ Conflict: ['a', 'b'] }, 'Conflict', false, false],
    [{ Unknown: ['ParseError', 'Timeout'] }, 'Unknown(ParseError, Timeout)', false, true],
    [{ Unknown: [] }, 'Unknown(no cause recorded)', false, true],
    [{ Unknown: 7 }, 'Unknown(no cause recorded)', false, true],
    [{ Resolved: 'ConventionDeviation' }, 'Unrecognised result ConventionDeviation', false, false],
    [{ Resolved: 'Unknown' }, 'Unrecognised result Unknown', false, false],
    [{ Resolved: ['EstablishedUnderModel'] }, 'Unrecognised state', false, false],
    [{ Resolved: 'EstablishedUnderModel', Unknown: [] }, 'Unrecognised state', false, false],
    ['EstablishedUnderModel', 'Unrecognised state', false, false],
    [null, 'Unrecognised state', false, false],
    [undefined, 'Unrecognised state', false, false],
  ];
  for (const [state, label, passing, unknown] of cases) {
    assert.deepEqual(verdict(state), { ...verdict(state), label, passing, unknown }, JSON.stringify(state));
    const [f] = findings(deep({ obligations: [obligation('a.ts:1:1', state)] }));
    assert.ok(f);
    assert.equal(f.label, label);
    assert.equal(severity(f), passing ? 'information' : 'warning');
    assert.equal(/^Check /.test(f.fix), !passing && !unknown && /^(Static|Reproduced)/.test(label));
  }
});

test('an unsupported or missing schema gives one message and no findings', () => {
  for (const schema of ['veryn.analysis/2', 'veryn.diff/0', 'veryn.analysis/0 ', '', 0, null, undefined]) {
    const parsed = parseReport(JSON.stringify({ schema, obligations: [obligation('a.ts:1:1', 'Unresolved')] }));
    assert.equal(parsed.ok, false);
    assert.match(parsed.ok ? '' : parsed.message, /^Unsupported veryn report: found .* reads veryn\.analysis\/0 and veryn\.analysis\/1\.$/);
  }
});

test('malformed and oversized reports are refused whole', () => {
  const bad = [
    '',
    '{',
    '[]',
    '"veryn.analysis/0"',
    'null',
    deep({ obligations: {} }),
    deep({ unknowns: 'none' }),
    deep({ coverage: null }),
    JSON.stringify({ schema: 'veryn.analysis/1' }),
    JSON.stringify({ schema: 'veryn.analysis/1', analysis: [] }),
    JSON.stringify({ schema: 'veryn.analysis/1', analysis: { obligations: [] } }),
    ' '.repeat(MAX_REPORT_BYTES + 1),
  ];
  for (const text of bad) {
    const parsed = parseReport(text);
    assert.equal(parsed.ok, false, text.slice(0, 40));
  }
});

test('a project report without deep analysis says so', () => {
  const parsed = parseReport(JSON.stringify({ schema: 'veryn.analysis/1', analysis: null, policy_status: 'no policy' }));
  assert.ok(parsed.ok);
  assert.ok(parsed.incomplete.includes('No deep analysis in this report (policy status: no policy)'));
});

test('a failed shared file is a named Unknown on that file', () => {
  const text = JSON.stringify({
    schema: 'veryn.analysis/1',
    analysis: null,
    shared: { 'a.py': { grammar: 'python', report: null, unmatched: [], failure: 'Panic' } },
  });
  assert.deepEqual(brief(findings(text)), ['a.py:1:1 Unknown(shared analysis failed: Panic) unknown']);
});

test('paths that are absolute or leave the workspace are refused and named', () => {
  const hostile = ['../x.ts', 'a/../../x.ts', '/etc/passwd', '/C:/x.ts', 'a\\b.ts', 'a//b.ts', './a.ts', 'a\u0000.ts', ''];
  for (const p of hostile) assert.ok(pathProblem(p), p);
  for (const p of ['a.ts', 'src/a b.ts', 'src/..a/b:c.ts']) assert.equal(pathProblem(p), undefined, p);
  const parsed = parseReport(
    deep({
      obligations: [
        ...hostile.map((p) => obligation(`${p}:1:1`, { Resolved: 'EstablishedUnderModel' })),
        obligation('ok.ts:2:3', 'Unresolved'),
        obligation('ok.ts:0:1', 'Unresolved'),
        obligation('ok.ts', 'Unresolved'),
        obligation(12, 'Unresolved'),
      ],
      unknowns: [{ path: '../../secret', cause: 'ParseError', function: null, at: null }],
      coverage: { skipped_files: [{ path: '/abs', reason: 'too_large' }] },
    }),
  );
  assert.ok(parsed.ok);
  assert.deepEqual(brief(parsed.findings), ['ok.ts:2:3 Unresolved']);
  assert.equal(parsed.incomplete.filter((g) => g.startsWith('Refused ')).length, hostile.length + 5);
  assert.ok(parsed.incomplete.includes('Refused obligations[0]: leaves the workspace'));
  assert.ok(parsed.incomplete.includes('Refused obligations[2]: absolute path'));
  assert.ok(parsed.incomplete.includes('Refused unknowns[0]: leaves the workspace'));
});

test('wrong types inside entries never throw and never invent a pass', () => {
  const junk = [null, 5, 'x', [], {}, [[]], { at: {} }, { site: 5 }, { site: { at: 'a.ts:1:1' }, state: [], evidence: 5, taints: 'x', requirement: [] }];
  const parsed = parseReport(
    deep({ obligations: junk, unknowns: junk, coverage: { unmodeled_sinks: junk, skipped_files: junk } }),
  );
  assert.ok(parsed.ok);
  assert.ok(parsed.findings.every((f) => !f.passing));
  assert.deepEqual(brief(parsed.findings), ['a.ts:1:1 Unrecognised state']);
  const project = JSON.stringify({
    schema: 'veryn.analysis/1',
    analysis: null,
    shared: { 'a.py': 5, '../b.py': {}, 'c.py': { report: { obligations: 1 }, unmatched: junk } },
    syntax_sinks: [...junk, { at: 'd.go:1:1', state: { Resolved: 'EstablishedUnderModel' } }],
    coverage: { files: junk },
  });
  const p = parseReport(project);
  assert.ok(p.ok);
  assert.ok(p.findings.every((f) => !f.passing && f.unknown));
  assert.ok(brief(p.findings).includes('d.go:1:1 Unknown(unrecognised syntax state) unknown'));
});

test('replacing any top-level part of a real report with junk never throws', () => {
  const real = JSON.parse(read('mixed.project.json')) as Record<string, unknown>;
  for (const key of Object.keys(real)) {
    for (const junk of [null, 0, 'x', [], {}, [null], { a: 1 }]) {
      const parsed = parseReport(JSON.stringify({ ...real, [key]: junk }));
      if (parsed.ok) assert.ok(parsed.findings.every((f) => !f.passing));
    }
  }
});

test('very long lists are cut with a visible note', () => {
  const unknowns = Array.from({ length: MAX_FINDINGS + 7 }, (_, i) => ({ path: 'a.ts', cause: 'Timeout', at: `a.ts:${i + 1}:1` }));
  const parsed = parseReport(deep({ unknowns }));
  assert.ok(parsed.ok);
  assert.equal(parsed.findings.length, MAX_FINDINGS);
  assert.deepEqual(parsed.hidden, { open: 7, passing: 0 });
  assert.ok(parsed.incomplete.includes('7 results that are not passes are not shown'));
});

test('report strings are bounded and control characters made visible', () => {
  assert.equal(clean('a\nb\u202ec\u0007'), 'a\\u{a}b\\u{202e}c\\u{7}');
  assert.equal(clean('x'.repeat(1000)).length, 301);
  const [f] = findings(deep({ unknowns: [{ path: 'a.ts', cause: 'Line\nBreak', at: 'a.ts:1:1' }] }));
  assert.equal(f?.label, 'Unknown(Line\\u{a}Break)');
});

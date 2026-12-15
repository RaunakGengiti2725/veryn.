// Runs the real extension entry point against a stand-in editor API and a real temporary folder.
import assert from 'node:assert/strict';
import * as fs from 'node:fs';
import Module from 'node:module';
import * as os from 'node:os';
import * as path from 'node:path';
import { after, before, test } from 'node:test';
import * as stub from './vscode-stub';
import type { Api } from '../src/extension';

const FIXTURES = path.join(__dirname, '../../test/fixtures');
const root = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'veryn-vscode-glue-')));
const source = path.join(root, 'src/workspace.ts');
const report = path.join(root, 'veryn-report.json');
const real = fs.readFileSync(path.join(FIXTURES, 'multibyte.deep.json'), 'utf8');
const { state } = stub;
let api: Api;

/** Writes a file and sets its modification time, in seconds. */
function put(file: string, text: string, seconds: number): void {
  fs.mkdirSync(path.dirname(file), { recursive: true });
  fs.writeFileSync(file, text);
  fs.utimesSync(file, seconds, seconds);
}

const shown = (): stub.Diagnostic[] => state.diagnostics.get(source) ?? [];

before(async () => {
  const loader = Module as unknown as { _resolveFilename(request: string, ...rest: unknown[]): string };
  const resolve = loader._resolveFilename;
  loader._resolveFilename = (request, ...rest) =>
    request === 'vscode' ? require.resolve('./vscode-stub') : resolve.call(loader, request, ...rest);
  put(source, fs.readFileSync(path.join(FIXTURES, 'multibyte.workspace.ts.txt'), 'utf8'), 1000);
  put(report, real, 2000);
  state.folder = root;
  api = (require('../src/extension') as typeof import('../src/extension')).activate({ subscriptions: [] } as never);
  await api.refresh();
});
after(() => fs.rmSync(root, { recursive: true, force: true }));

test('a report newer than the file gives a fresh diagnostic at the right place', () => {
  const [d, ...rest] = shown();
  assert.equal(rest.length, 0);
  assert.ok(d);
  assert.equal(d.message, 'veryn StaticCandidate: sink query (not a pass)');
  assert.equal(d.severity, stub.DiagnosticSeverity.Warning);
  assert.equal(d.tags, undefined);
  assert.deepEqual([d.range.start.line, d.range.start.character], [5, 24]);
  assert.equal(state.status.text, 'veryn: 1 open, 0 unknown, 0 passing (report file, freshness by file time)');
});

test('the hover is untrusted Markdown with evidence and advice', () => {
  const hover = state.hover?.provideHover({ uri: stub.Uri.file(source), isDirty: false }, new stub.Position(5, 30));
  assert.ok(hover);
  assert.equal(hover.contents.isTrusted, false);
  assert.equal(hover.contents.supportHtml, false);
  assert.ok(hover.contents.value.includes('**Evidence**'));
  assert.ok(hover.contents.value.includes('**Suggested fix** Check Allowed'));
  assert.equal(state.hover?.provideHover({ uri: stub.Uri.file(source), isDirty: false }, new stub.Position(0, 0)), undefined);
});

test('typing marks the diagnostic stale at once, and undoing clears the mark', () => {
  const document = { uri: stub.Uri.file(source), isDirty: true };
  state.documents = [document];
  state.changed.fire({ document });
  assert.match(shown()[0]?.message ?? '', /^\[stale: unsaved edits\] veryn StaticCandidate/);
  assert.deepEqual(shown()[0]?.tags, [stub.DiagnosticTag.Unnecessary]);
  assert.match(state.status.text, /^veryn: STALE in 1 file, 1 open, 0 unknown, 0 passing/);
  document.isDirty = false;
  state.changed.fire({ document });
  assert.equal(shown()[0]?.message, 'veryn StaticCandidate: sink query (not a pass)');
  state.documents = [];
});

test('a save after the report keeps it stale until a newer report arrives', async () => {
  fs.utimesSync(source, 3000, 3000);
  state.saved.fire({ uri: stub.Uri.file(source), isDirty: false });
  assert.match(shown()[0]?.message ?? '', /^\[stale: file changed after the analysis\]/);
  await api.refresh();
  assert.match(shown()[0]?.message ?? '', /^\[stale: file changed after the analysis\]/, 'the same old report is still stale');
  fs.utimesSync(report, 4000, 4000);
  await api.refresh();
  assert.equal(shown()[0]?.message, 'veryn StaticCandidate: sink query (not a pass)');
  assert.match(state.status.text, /^veryn: 1 open, 0 unknown, 0 passing/);
});

test('deleting the file marks its findings stale', () => {
  const text = fs.readFileSync(source, 'utf8');
  fs.rmSync(source);
  state.fileDeleted.fire(stub.Uri.file(source));
  assert.match(shown()[0]?.message ?? '', /^\[stale: file is missing\]/);
  put(source, text, 1000);
  state.fileChanged.fire(stub.Uri.file(source));
  assert.equal(shown()[0]?.message, 'veryn StaticCandidate: sink query (not a pass)');
});

test('a report that no longer matches the text is stale, not misplaced silently', async () => {
  put(source, 'short\n', 1000);
  await api.refresh();
  assert.match(shown()[0]?.message ?? '', /^\[stale: position not found in the file\]/);
  put(source, fs.readFileSync(path.join(FIXTURES, 'multibyte.workspace.ts.txt'), 'utf8'), 1000);
});

test('an unsupported report clears every diagnostic and says why', async () => {
  await api.refresh();
  assert.equal(shown().length, 1);
  put(report, JSON.stringify({ ...JSON.parse(real), schema: 'veryn.analysis/9' }), 5000);
  state.fileChanged.fire(stub.Uri.file(report));
  await new Promise((done) => setTimeout(done, 500));
  assert.equal(state.diagnostics.size, 0);
  assert.equal(state.status.text, 'veryn: no result');
  assert.match(state.status.tooltip, /^Unsupported veryn report: found "veryn\.analysis\/9"/);
  fs.rmSync(report);
  await api.refresh();
  assert.equal(state.status.tooltip, 'No veryn report file found.');
});

test('a report path outside the folder is refused', async () => {
  state.workspaceSettings['veryn.reportPath'] = '../elsewhere.json';
  await api.refresh();
  assert.match(state.status.tooltip, /must be a relative path inside the workspace folder/);
  delete state.workspaceSettings['veryn.reportPath'];
});

test('the binary runs only from user settings in a trusted workspace', { skip: process.platform === 'win32' }, async () => {
  const script = path.join(root, 'fake-veryn');
  const out = path.join(root, 'canned.json');
  fs.writeFileSync(out, real);
  fs.writeFileSync(script, `#!/bin/sh\ncat "${out}"\n`, { mode: 0o755 });

  state.workspaceSettings['veryn.binaryPath'] = script;
  await api.run();
  assert.equal(state.diagnostics.size, 0, 'a workspace value is never executed');
  assert.equal(state.warnings.length, 1);

  delete state.workspaceSettings['veryn.binaryPath'];
  state.userSettings['veryn.binaryPath'] = script;
  state.trusted = false;
  await api.run();
  assert.equal(state.diagnostics.size, 0, 'nothing runs in an untrusted workspace');
  assert.equal(state.warnings.length, 2);

  state.trusted = true;
  await api.run();
  assert.equal(shown()[0]?.message, 'veryn StaticCandidate: sink query (not a pass)');
  assert.equal(state.warnings.length, 2);

  fs.writeFileSync(script, '#!/bin/sh\necho "veryn: boom" >&2\nexit 1\n', { mode: 0o755 });
  await api.run();
  assert.match(shown()[0]?.message ?? '', /^\[stale: analysis failed\]/);
  assert.match(state.status.tooltip, /veryn did not produce a report \(exit\): exit code 1: veryn: boom/);
});

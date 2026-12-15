// Cases that once showed a stale or incomplete result as fresh or complete.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import * as fs from 'node:fs';
import Module from 'node:module';
import * as os from 'node:os';
import * as path from 'node:path';
import { after, before, test } from 'node:test';
import * as stub from './vscode-stub';
import type { Api } from '../src/extension';

const FIXTURES = path.join(__dirname, '../../test/fixtures');
const tmp = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'veryn-vscode-regress-')));
const root = path.join(tmp, 'ws');
const source = path.join(root, 'src/workspace.ts');
const report = path.join(root, 'veryn-report.json');
const real = fs.readFileSync(path.join(FIXTURES, 'multibyte.deep.json'), 'utf8');
const text = fs.readFileSync(path.join(FIXTURES, 'multibyte.workspace.ts.txt'), 'utf8');
const FRESH = 'veryn StaticCandidate: sink query (not a pass)';
const { state } = stub;
const posix = process.platform !== 'win32';
let api: Api;

function put(file: string, content: string, seconds?: number): void {
  fs.mkdirSync(path.dirname(file), { recursive: true });
  fs.writeFileSync(file, content);
  if (seconds !== undefined) fs.utimesSync(file, seconds, seconds);
}

const messages = (file = source): string[] => (state.diagnostics.get(file) ?? []).map((d) => d.message);
const sleep = (ms: number): Promise<void> => new Promise((done) => setTimeout(done, ms));

/** Puts the good file and report back and reloads. */
async function reset(): Promise<void> {
  state.documents = [];
  // Remove first: an earlier case may have left a link here, and writing through it would follow the link.
  fs.rmSync(source, { force: true });
  put(source, text, 1000);
  put(report, real, 2000);
  await api.refresh();
  assert.deepEqual(messages(), [FRESH]);
}

before(async () => {
  const loader = Module as unknown as { _resolveFilename(request: string, ...rest: unknown[]): string };
  const resolve = loader._resolveFilename;
  loader._resolveFilename = (request, ...rest) =>
    request === 'vscode' ? require.resolve('./vscode-stub') : resolve.call(loader, request, ...rest);
  put(source, text, 1000);
  put(report, real, 2000);
  state.folder = root;
  api = (require('../src/extension') as typeof import('../src/extension')).activate({ subscriptions: [] } as never);
  await api.refresh();
});
after(() => fs.rmSync(tmp, { recursive: true, force: true }));

test('a file as new as the report is stale', async () => {
  await reset();
  fs.utimesSync(source, 2000, 2000);
  state.fileChanged.fire(stub.Uri.file(source));
  assert.match(messages()[0] ?? '', /^\[stale: file changed/);
  fs.utimesSync(source, 1999.999, 1999.999);
  state.fileChanged.fire(stub.Uri.file(source));
  assert.deepEqual(messages(), [FRESH]);
});

test('results from a report file always carry the file-time caution', async () => {
  await reset();
  assert.match(state.status.text, /\(report file, freshness by file time\)$/);
  assert.ok(state.status.backgroundColor, 'warning colour');
  const hover = state.hover?.provideHover({ uri: stub.Uri.file(source), isDirty: false }, new stub.Position(5, 30));
  assert.match(hover?.contents.value ?? '', /judged by file times/);
});

test('deleting a folder marks the findings of the files in it stale', async () => {
  await reset();
  fs.rmSync(path.join(root, 'src'), { recursive: true });
  state.fileDeleted.fire(stub.Uri.file(path.join(root, 'src')));
  assert.match(messages()[0] ?? '', /^\[stale: file is missing\]/);
});

test('a change the watcher missed is noticed on hover and on window focus', async () => {
  await reset();
  fs.utimesSync(source, 2500, 2500);
  const hover = state.hover?.provideHover({ uri: stub.Uri.file(source), isDirty: false }, new stub.Position(5, 30));
  assert.match(hover?.contents.value ?? '', /\*\*Stale\*\*/);
  await reset();
  fs.utimesSync(source, 2500, 2500);
  state.windowState.fire({ focused: true });
  assert.match(messages()[0] ?? '', /^\[stale: file changed/);
});

test('a document of another scheme with the same path does not count as an edit', async () => {
  await reset();
  const document = { uri: stub.Uri.other('git', source), isDirty: true };
  state.documents = [document];
  state.changed.fire({ document });
  state.fileChanged.fire(stub.Uri.file(source));
  assert.deepEqual(messages(), [FRESH]);
});

test('a source path that is a link to a file outside the folder is not read', { skip: !posix }, async () => {
  await reset();
  const outside = path.join(tmp, 'outside.ts');
  put(outside, text, 1000);
  fs.rmSync(source);
  fs.symlinkSync(outside, source);
  await api.refresh();
  assert.match(messages()[0] ?? '', /^\[stale: file cannot be read\]/);
  fs.rmSync(source);
});

test('a source path that is a link to a pipe does not hang', { skip: !posix, timeout: 5000 }, async () => {
  await reset();
  const pipe = path.join(tmp, 'pipe');
  execFileSync('mkfifo', [pipe]);
  fs.rmSync(source);
  fs.symlinkSync(pipe, source);
  const done = api.refresh().then(() => true);
  const finished = await Promise.race([done, sleep(1000).then(() => false)]);
  // Opening the pipe for writing releases a reader that is stuck on it, so a failing run still ends.
  fs.closeSync(fs.openSync(pipe, fs.constants.O_RDWR | fs.constants.O_NONBLOCK));
  await done;
  assert.equal(finished, true, 'reload returned within a second');
  assert.match(messages()[0] ?? '', /^\[stale: file cannot be read\]/);
  fs.rmSync(source);
});

test('a half-written report keeps the earlier findings, marked stale', async () => {
  await reset();
  put(report, '{"schema":"veryn.analysis/0","obligations":[', 3000);
  await api.refresh();
  assert.deepEqual(messages(), [`[stale: report unreadable] ${FRESH}`]);
  assert.match(state.status.text, /^veryn: STALE/);
  put(report, real, 3100);
  await api.refresh();
  assert.deepEqual(messages(), [FRESH]);
});

test('the report file is not reported even when a report lists it', async () => {
  await reset();
  const listed = JSON.parse(real);
  listed.unknowns.push({ path: 'veryn-report.json', cause: 'ParseError', function: null, at: null });
  put(report, JSON.stringify(listed), 2000);
  await api.refresh();
  assert.deepEqual(messages(), [FRESH]);
  assert.deepEqual(messages(report), []);
});

test('an unsupported report still clears everything', async () => {
  await reset();
  put(report, JSON.stringify({ ...JSON.parse(real), schema: 'veryn.analysis/9' }), 3000);
  await api.refresh();
  assert.equal(state.diagnostics.size, 0);
  assert.equal(state.status.text, 'veryn: no result');
});

test('with no report at all the status bar is quiet', async () => {
  await reset();
  fs.rmSync(report);
  await api.refresh();
  assert.equal(state.diagnostics.size, 0);
  assert.equal(state.status.text, 'veryn: no report');
  assert.equal(state.status.backgroundColor, undefined);
});

test('a failed run keeps the earlier findings, marked stale', { skip: !posix, timeout: 10_000 }, async () => {
  await reset();
  const script = path.join(tmp, 'failing');
  fs.writeFileSync(script, '#!/bin/sh\nexit 7\n', { mode: 0o755 });
  state.userSettings['veryn.binaryPath'] = script;
  await api.run();
  assert.deepEqual(messages(), [`[stale: analysis failed] ${FRESH}`]);
  assert.match(state.status.tooltip, /exit code 7/);
});

test('a slow older run never replaces a fast newer one', { skip: !posix, timeout: 10_000 }, async () => {
  await reset();
  const passing = JSON.parse(real);
  passing.obligations[0].state = { Resolved: 'EstablishedUnderModel' };
  put(path.join(tmp, 'old.json'), JSON.stringify(passing));
  put(path.join(tmp, 'new.json'), real);
  const slow = path.join(tmp, 'slow');
  const fast = path.join(tmp, 'fast');
  fs.writeFileSync(slow, `#!/bin/sh\nsleep 1\ncat "${path.join(tmp, 'old.json')}"\n`, { mode: 0o755 });
  fs.writeFileSync(fast, `#!/bin/sh\ncat "${path.join(tmp, 'new.json')}"\n`, { mode: 0o755 });
  state.userSettings['veryn.binaryPath'] = slow;
  const older = api.run();
  await sleep(100);
  state.userSettings['veryn.binaryPath'] = fast;
  await Promise.all([older, api.run()]);
  await sleep(1200);
  assert.deepEqual(messages(), [FRESH]);
  assert.match(state.status.text, /^veryn: 1 open, 0 unknown, 0 passing/);
});

test('a slow reload that was replaced by a newer request does not come back', { timeout: 20_000 }, async () => {
  await reset();
  fs.rmSync(report);
  await api.refresh();
  // A large report takes a while to read; the run that replaces it fails at once.
  put(report, JSON.stringify({ ...JSON.parse(real), pad: 'x'.repeat(20 * 1024 * 1024) }), 2000);
  state.userSettings['veryn.binaryPath'] = path.join(tmp, 'no-such-binary');
  await Promise.all([api.refresh(), api.run()]);
  await sleep(300);
  assert.equal(state.diagnostics.size, 0);
  assert.equal(state.status.text, 'veryn: no result');
  assert.match(state.status.tooltip, /^veryn did not produce a report \(spawn\)/);
});

test('a run is dated at its start: a save during the run is stale', { skip: !posix, timeout: 10_000 }, async () => {
  await reset();
  const slow = path.join(tmp, 'slow2');
  fs.writeFileSync(slow, `#!/bin/sh\nsleep 1\ncat "${path.join(tmp, 'new.json')}"\n`, { mode: 0o755 });
  state.userSettings['veryn.binaryPath'] = slow;
  const run = api.run();
  await sleep(300);
  put(source, text);
  await run;
  assert.match(messages()[0] ?? '', /^\[stale: file changed/);
  assert.doesNotMatch(state.status.text, /report file/);
});

test('a relative binary path is refused', { skip: !posix, timeout: 10_000 }, async () => {
  await reset();
  fs.rmSync(report);
  await api.refresh();
  fs.writeFileSync(path.join(root, 'veryn-here'), `#!/bin/sh\ncat "${path.join(tmp, 'new.json')}"\n`, { mode: 0o755 });
  state.userSettings['veryn.binaryPath'] = './veryn-here';
  const before = state.warnings.length;
  await api.run();
  assert.equal(state.diagnostics.size, 0);
  assert.equal(state.warnings.length, before + 1);
  assert.match(state.warnings.at(-1) ?? '', /absolute/);
});

test('saving with run-on-save but no binary does nothing and shows no message', async () => {
  await reset();
  delete state.userSettings['veryn.binaryPath'];
  state.workspaceSettings['veryn.runOnSave'] = true;
  const before = state.warnings.length;
  state.saved.fire({ uri: stub.Uri.file(source), isDirty: false });
  await sleep(50);
  assert.equal(state.warnings.length, before);
  delete state.workspaceSettings['veryn.runOnSave'];
});

test('changing the workspace folder switches to the new folder', async () => {
  await reset();
  const other = path.join(tmp, 'other');
  put(path.join(other, 'src/workspace.ts'), text, 1000);
  put(path.join(other, 'veryn-report.json'), real, 2000);
  state.folder = other;
  state.foldersChanged.fire();
  await sleep(300);
  assert.deepEqual(messages(), []);
  assert.deepEqual(messages(path.join(other, 'src/workspace.ts')), [FRESH]);
  state.folder = root;
  state.foldersChanged.fire();
  await sleep(300);
});

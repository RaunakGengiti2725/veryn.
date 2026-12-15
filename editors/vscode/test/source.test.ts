import assert from 'node:assert/strict';
import * as fs from 'node:fs';
import * as os from 'node:os';
import * as path from 'node:path';
import { after, test } from 'node:test';
import { analyzeArgs, commandSource, fileSource, isInside, readBounded, run } from '../src/source';

const FAKE = path.join(__dirname, '../../test/fake-veryn.js');
const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'veryn-vscode-source-'));
after(() => fs.rmSync(dir, { recursive: true, force: true }));

const limits = { cwd: dir, timeoutMs: 10_000, maxBytes: 1024 * 1024 };
const never = new AbortController().signal;
const fake = (mode: string, ...rest: string[]): Promise<Awaited<ReturnType<typeof run>>> =>
  run(process.execPath, [FAKE, mode, ...rest], limits, never);

test('a bounded read returns the whole file or nothing', async () => {
  const file = path.join(dir, 'ten.txt');
  fs.writeFileSync(file, '0123456789');
  assert.equal(await readBounded(file, 10), '0123456789');
  assert.equal(await readBounded(file, 9), undefined);
  assert.equal(await readBounded(path.join(dir, 'absent'), 10), undefined);
  assert.equal(await readBounded(dir, 10), undefined);
});

test('the file source reports the file time, and refuses missing, large or outside files', async () => {
  const root = path.join(dir, 'ws');
  fs.mkdirSync(root);
  const file = path.join(root, 'report.json');
  fs.writeFileSync(file, '{"schema":"x"}');
  fs.utimesSync(file, 1000, 1000);
  assert.deepEqual(await fileSource(root, file, 100)(never), { text: '{"schema":"x"}', asOfMs: 1_000_000 });
  assert.deepEqual(await fileSource(root, file, 5)(never), { error: 'The veryn report is too large to read.' });
  assert.deepEqual(await fileSource(root, path.join(root, 'none.json'), 100)(never), { error: 'No veryn report file found.' });
  assert.deepEqual(await fileSource(root, root, 100)(never), { error: 'The veryn report path leaves the workspace.' });
  const outside = path.join(dir, 'outside.json');
  fs.writeFileSync(outside, '{}');
  assert.equal(await isInside(root, outside), false);
  assert.equal(await isInside(root, file), true);
  if (process.platform !== 'win32') {
    const link = path.join(root, 'link.json');
    fs.symlinkSync(outside, link);
    assert.deepEqual(await fileSource(root, link, 100)(never), { error: 'The veryn report path leaves the workspace.' });
  }
});

test('a successful run returns stdout, and arguments are passed without a shell', async () => {
  const marker = path.join(dir, 'made-by-shell');
  const tricky = [`; touch ${marker}`, `$(touch ${marker})`, '`id`', '--x="y z"', '*'];
  const result = await fake('ok', ...tricky);
  assert.deepEqual(result, { ok: true, stdout: JSON.stringify({ args: tricky }) });
  assert.equal(fs.existsSync(marker), false);
});

test('a non-zero exit is an error that carries stderr', async () => {
  assert.deepEqual(await fake('fail'), { ok: false, why: 'exit', detail: 'exit code 3: veryn: no policy.toml' });
});

test('a run past the time limit is stopped', async () => {
  const started = Date.now();
  const result = await run(process.execPath, [FAKE, 'hang'], { ...limits, timeoutMs: 300 }, never);
  assert.deepEqual(result, { ok: false, why: 'timeout', detail: 'no result within 300 ms' });
  assert.ok(Date.now() - started < 5000);
});

test('too much output is stopped', async () => {
  const result = await run(process.execPath, [FAKE, 'big'], { ...limits, maxBytes: 200_000 }, never);
  assert.deepEqual(result, { ok: false, why: 'oversize', detail: 'more than 200000 bytes of output' });
});

test('a superseded run is cancelled, before or after it starts', async () => {
  const controller = new AbortController();
  const pending = run(process.execPath, [FAKE, 'hang'], limits, controller.signal);
  setTimeout(() => controller.abort(), 100);
  assert.deepEqual(await pending, { ok: false, why: 'cancelled', detail: 'superseded' });
  assert.deepEqual(await run(process.execPath, [FAKE, 'ok'], limits, controller.signal), {
    ok: false,
    why: 'cancelled',
    detail: 'superseded',
  });
});

test('a binary that cannot start is an error', async () => {
  const result = await run(path.join(dir, 'no-such-binary'), [], limits, never);
  assert.equal(result.ok, false);
  assert.equal(result.ok ? '' : result.why, 'spawn');
});

test('the command source asks for a project report and dates it at the start of the run', { skip: process.platform === 'win32' }, async () => {
  assert.deepEqual(analyzeArgs('/ws'), ['analyze', '/ws', '--coverage', '--format', 'json']);
  const script = path.join(dir, 'veryn-script');
  fs.writeFileSync(script, `#!/bin/sh\nexec "${process.execPath}" "${FAKE}" ok "$@"\n`, { mode: 0o755 });
  const before = Date.now();
  const event = await commandSource(script, dir, { timeoutMs: 10_000, maxBytes: 1000 })(never);
  assert.ok('text' in event);
  assert.deepEqual(JSON.parse(event.text), { args: analyzeArgs(dir) });
  assert.ok(event.asOfMs >= before && event.asOfMs <= Date.now());
  const failed = await commandSource(path.join(dir, 'absent'), dir, { timeoutMs: 1000, maxBytes: 1000 })(never);
  assert.ok('error' in failed);
  assert.match(failed.error, /^veryn did not produce a report \(spawn\)/);
});

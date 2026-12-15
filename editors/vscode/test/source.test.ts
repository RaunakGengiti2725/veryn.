import assert from 'node:assert/strict';
import * as fs from 'node:fs';
import * as os from 'node:os';
import * as path from 'node:path';
import { after, test } from 'node:test';
import { execFileSync } from 'node:child_process';
import { analyzeArgs, commandSource, fileSource, isInside, readBounded, readInside, run, sourceTime } from '../src/source';

const FAKE = path.join(__dirname, '../../test/fake-veryn.js');
const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'veryn-vscode-source-'));
after(() => fs.rmSync(dir, { recursive: true, force: true }));

const limits = { cwd: dir, timeoutMs: 10_000, maxBytes: 1024 * 1024 };
const never = new AbortController().signal;
const posix = process.platform !== 'win32';
/** Every test that starts a process has a limit, so a kill that does not work fails instead of hanging. */
const timed = { timeout: 20_000 };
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

test('the file source reports the file time, and refuses missing, large, outside or irregular files', async () => {
  const root = path.join(dir, 'ws');
  fs.mkdirSync(path.join(root, 'sub'), { recursive: true });
  const file = path.join(root, 'report.json');
  fs.writeFileSync(file, '{"schema":"x"}');
  fs.utimesSync(file, 1000, 1000);
  assert.deepEqual(await fileSource(root, file, 100)(never), { text: '{"schema":"x"}', asOfMs: 1_000_000, byFileTime: true });
  assert.deepEqual(await fileSource(root, file, 5)(never), { error: 'The veryn report is too large to read.', stale: 'report unreadable' });
  assert.deepEqual(await fileSource(root, path.join(root, 'none.json'), 100)(never), { error: 'No veryn report file found.' });
  assert.deepEqual(await fileSource(root, root, 100)(never), { error: 'The veryn report path leaves the workspace.' });
  assert.deepEqual(await fileSource(root, path.join(root, 'sub'), 100)(never), { error: 'The veryn report path is not a regular file.' });
  const outside = path.join(dir, 'outside.json');
  fs.writeFileSync(outside, '{}');
  assert.equal(await isInside(root, outside), false);
  assert.equal(await isInside(root, file), true);
  if (posix) {
    const link = path.join(root, 'link.json');
    fs.symlinkSync(outside, link);
    assert.deepEqual(await fileSource(root, link, 100)(never), { error: 'The veryn report path leaves the workspace.' });
  }
});

test('a pipe is never opened, as a report or as a source file', { skip: !posix, timeout: 5000 }, async () => {
  const root = path.join(dir, 'pipes');
  fs.mkdirSync(root);
  const pipe = path.join(root, 'pipe');
  execFileSync('mkfifo', [pipe]);
  const started = Date.now();
  assert.equal(await readBounded(pipe, 100), undefined);
  assert.equal(await readInside(root, pipe, 100), undefined);
  assert.deepEqual(await fileSource(root, pipe, 100)(never), { error: 'The veryn report path is not a regular file.' });
  assert.equal(sourceTime(fs.realpathSync(root), pipe), 'unreadable');
  assert.ok(Date.now() - started < 1000);
});

test('a source file is read and dated only when it resolves to a regular file inside the folder', { skip: !posix }, async () => {
  const root = path.join(dir, 'inside');
  fs.mkdirSync(path.join(root, 'sub'), { recursive: true });
  const real = fs.realpathSync(root);
  const good = path.join(root, 'sub/a.ts');
  fs.writeFileSync(good, 'inside');
  fs.utimesSync(good, 1234, 1234);
  const secret = path.join(dir, 'secret.ts');
  fs.writeFileSync(secret, 'outside');
  fs.symlinkSync(secret, path.join(root, 'leak.ts'));
  fs.symlinkSync(dir, path.join(root, 'up'));
  fs.symlinkSync(good, path.join(root, 'alias.ts'));
  fs.symlinkSync(path.join(root, 'nowhere'), path.join(root, 'dangling.ts'));

  assert.equal(await readInside(root, good, 100), 'inside');
  assert.equal(await readInside(root, path.join(root, 'alias.ts'), 100), 'inside', 'a link that stays inside is fine');
  assert.equal(await readInside(root, path.join(root, 'leak.ts'), 100), undefined);
  assert.equal(await readInside(root, path.join(root, 'up/secret.ts'), 100), undefined, 'a linked folder on the way out');
  assert.equal(await readInside(root, path.join(root, 'sub'), 100), undefined);
  assert.equal(await readInside(root, good, 5), undefined);

  assert.equal(sourceTime(real, good), 1_234_000);
  assert.equal(sourceTime(real, path.join(root, 'alias.ts')), 1_234_000);
  assert.equal(sourceTime(real, path.join(root, 'leak.ts')), 'unreadable');
  assert.equal(sourceTime(real, path.join(root, 'up/secret.ts')), 'unreadable');
  assert.equal(sourceTime(real, path.join(root, 'sub')), 'unreadable');
  assert.equal(sourceTime(real, path.join(root, 'dangling.ts')), 'missing');
  assert.equal(sourceTime(real, path.join(root, 'absent.ts')), 'missing');
});

test('a successful run returns stdout, and arguments are passed without a shell', timed, async () => {
  const marker = path.join(dir, 'made-by-shell');
  const tricky = [`; touch ${marker}`, `$(touch ${marker})`, '`id`', '--x="y z"', '*'];
  const result = await fake('ok', ...tricky);
  assert.deepEqual(result, { ok: true, stdout: JSON.stringify({ args: tricky }) });
  assert.equal(fs.existsSync(marker), false);
});

test('a non-zero exit is an error that carries stderr', timed, async () => {
  assert.deepEqual(await fake('fail'), { ok: false, why: 'exit', detail: 'exit code 3: veryn: no policy.toml' });
});

test('a run past the time limit is stopped', timed, async () => {
  const started = Date.now();
  const pidFile = path.join(dir, 'hang.pid');
  const result = await run(process.execPath, [FAKE, 'hang', pidFile], { ...limits, timeoutMs: 300 }, never);
  assert.deepEqual(result, { ok: false, why: 'timeout', detail: 'no result within 300 ms' });
  assert.ok(Date.now() - started < 5000);
  // The process itself must be gone, not only the wait for it.
  await new Promise((done) => setTimeout(done, 200));
  const pid = Number(fs.readFileSync(pidFile, 'utf8'));
  let alive = true;
  try {
    // Signal 9 to a process that is already gone throws; if it is still there this ends it, so the test run can end.
    process.kill(pid, 'SIGKILL');
  } catch {
    alive = false;
  }
  assert.equal(alive, false, 'the process was still alive after the time limit');
});

test('too much output is stopped', timed, async () => {
  const result = await run(process.execPath, [FAKE, 'big'], { ...limits, maxBytes: 200_000 }, never);
  assert.deepEqual(result, { ok: false, why: 'oversize', detail: 'more than 200000 bytes of output' });
});

test('a superseded run is cancelled, before or after it starts', timed, async () => {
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

test('a binary that cannot start is an error', timed, async () => {
  const result = await run(path.join(dir, 'no-such-binary'), [], limits, never);
  assert.equal(result.ok, false);
  assert.equal(result.ok ? '' : result.why, 'spawn');
});

test('the command source asks for a project report and dates it at the start of the run', { skip: !posix, timeout: 20_000 }, async () => {
  assert.deepEqual(analyzeArgs('/ws'), ['analyze', '/ws', '--coverage', '--format', 'json']);
  const script = path.join(dir, 'veryn-script');
  fs.writeFileSync(script, `#!/bin/sh\nsleep 1\nexec "${process.execPath}" "${FAKE}" ok "$@"\n`, { mode: 0o755 });
  const before = Date.now();
  const event = await commandSource(script, dir, { timeoutMs: 10_000, maxBytes: 1000 })(never);
  assert.ok('text' in event);
  assert.deepEqual(JSON.parse(event.text), { args: analyzeArgs(dir) });
  assert.equal(event.byFileTime, false);
  // The run took a second; the date is from before it, not from its end.
  assert.ok(event.asOfMs >= before && event.asOfMs < before + 500, `${event.asOfMs - before} ms after the start`);
  const failed = await commandSource(path.join(dir, 'absent'), dir, { timeoutMs: 1000, maxBytes: 1000 })(never);
  assert.ok('error' in failed);
  assert.match(failed.error, /^veryn did not produce a report \(spawn\)/);
  assert.equal(failed.stale, 'analysis failed');
});

test('a killed run does not wait for a process the program left behind', { skip: !posix, timeout: 5000 }, async () => {
  // The background sleep inherits the pipes and outlives the kill of the script itself.
  const script = path.join(dir, 'leaves-child');
  fs.writeFileSync(script, '#!/bin/sh\nsleep 3 &\nsleep 30\n', { mode: 0o755 });
  const started = Date.now();
  const result = await run(script, [], { ...limits, timeoutMs: 200 }, never);
  assert.equal(result.ok ? '' : result.why, 'timeout');
  assert.ok(Date.now() - started < 1500);
});

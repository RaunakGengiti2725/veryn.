// Where report text comes from. Node built-ins only; no editor API.

import { spawn } from 'node:child_process';
import * as fs from 'node:fs';
import * as path from 'node:path';

export type ReportEvent =
  | {
      text: string;
      /** The latest moment the analysed files are known to match the report. */
      asOfMs: number;
      /**
       * True when `asOfMs` is only the report file's own time. That is when the
       * analysis ended, so a file saved while it ran looks older than the report.
       */
      byFileTime: boolean;
    }
  /** `stale` is set when earlier results may stay on screen, marked stale for that reason. */
  | { error: string; stale?: string };

/**
 * The one seam between the extension and whatever produces reports. Today a
 * file reader and a process runner implement it; a daemon client can be a
 * third without touching the display code.
 */
export type ReportSource = (signal: AbortSignal) => Promise<ReportEvent>;

/**
 * Reads a regular file of at most `maxBytes`. A larger file is an error,
 * never a truncated read. Anything that is not a regular file is not opened,
 * so a named pipe cannot block the read.
 */
export async function readBounded(file: string, maxBytes: number): Promise<string | undefined> {
  let handle: fs.promises.FileHandle | undefined;
  try {
    if (!(await fs.promises.stat(file)).isFile()) return undefined;
    // O_NONBLOCK keeps the open from waiting if the path became a pipe after the check.
    handle = await fs.promises.open(file, fs.constants.O_RDONLY | (fs.constants.O_NONBLOCK ?? 0));
    const stat = await handle.stat();
    if (!stat.isFile() || stat.size > maxBytes) return undefined;
    // One spare byte shows whether the file grew past its stated size.
    const buffer = Buffer.alloc(stat.size + 1);
    let size = 0;
    for (;;) {
      const { bytesRead } = await handle.read(buffer, size, buffer.length - size, null);
      size += bytesRead;
      if (bytesRead === 0 || size === buffer.length) break;
    }
    return size > stat.size ? undefined : buffer.toString('utf8', 0, size);
  } catch {
    return undefined;
  } finally {
    await handle?.close();
  }
}

/** True when `file`, after resolving symbolic links, lies inside `root`. */
export async function isInside(root: string, file: string): Promise<boolean> {
  try {
    const [r, f] = await Promise.all([fs.promises.realpath(root), fs.promises.realpath(file)]);
    return f.startsWith(r + path.sep);
  } catch {
    return false;
  }
}

/** Reads a file only when it is a regular file that resolves inside `root`. */
export async function readInside(root: string, file: string, maxBytes: number): Promise<string | undefined> {
  return (await isInside(root, file)) ? readBounded(file, maxBytes) : undefined;
}

/**
 * Modification time of a source file named by a report. A path that resolves
 * outside `realRoot` (already resolved), or to something that is not a regular
 * file, is unreadable and is not examined further.
 */
export function sourceTime(realRoot: string, file: string): number | 'missing' | 'unreadable' {
  try {
    const real = fs.realpathSync(file);
    if (!real.startsWith(realRoot + path.sep)) return 'unreadable';
    const stat = fs.statSync(real);
    return stat.isFile() ? stat.mtimeMs : 'unreadable';
  } catch {
    return 'missing';
  }
}

export const NO_REPORT = 'No veryn report file found.';

/** Reads a report file that must stay inside `root`. The report is as old as the file. */
export function fileSource(root: string, file: string, maxBytes: number): ReportSource {
  return async () => {
    const stale = 'report unreadable';
    let stat: fs.Stats;
    try {
      stat = await fs.promises.stat(file);
    } catch {
      return { error: NO_REPORT };
    }
    if (!(await isInside(root, file))) return { error: 'The veryn report path leaves the workspace.' };
    if (!stat.isFile()) return { error: 'The veryn report path is not a regular file.' };
    if (stat.size > maxBytes) return { error: 'The veryn report is too large to read.', stale };
    const text = await readBounded(file, maxBytes);
    if (text === undefined) return { error: 'The veryn report could not be read.', stale };
    return { text, asOfMs: stat.mtimeMs, byFileTime: true };
  };
}

export type RunResult =
  | { ok: true; stdout: string }
  | { ok: false; why: 'spawn' | 'exit' | 'timeout' | 'oversize' | 'cancelled'; detail: string };

export interface RunLimits {
  cwd: string;
  timeoutMs: number;
  maxBytes: number;
}

/**
 * Runs a program with an argument array and no shell. Stops it when the time
 * limit passes, when it prints more than `maxBytes`, or when `signal` aborts.
 * The program inherits this process's environment.
 */
export function run(
  binary: string,
  args: readonly string[],
  limits: RunLimits,
  signal: AbortSignal,
): Promise<RunResult> {
  return new Promise((resolve) => {
    if (signal.aborted) return resolve({ ok: false, why: 'cancelled', detail: 'superseded' });
    const child = spawn(binary, [...args], {
      cwd: limits.cwd,
      shell: false,
      windowsHide: true,
      stdio: ['ignore', 'pipe', 'pipe'],
    });
    const chunks: Buffer[] = [];
    let size = 0;
    let stderr = '';
    let done = false;
    const finish = (result: RunResult): void => {
      if (done) return;
      done = true;
      clearTimeout(timer);
      signal.removeEventListener('abort', onAbort);
      child.kill('SIGKILL');
      // A process the child started may still hold the pipes open; stop reading them.
      child.stdout.destroy();
      child.stderr.destroy();
      resolve(result);
    };
    const onAbort = (): void => finish({ ok: false, why: 'cancelled', detail: 'superseded' });
    const timer = setTimeout(
      () => finish({ ok: false, why: 'timeout', detail: `no result within ${limits.timeoutMs} ms` }),
      limits.timeoutMs,
    );
    signal.addEventListener('abort', onAbort);
    child.stdout.on('data', (chunk: Buffer) => {
      size += chunk.length;
      if (size > limits.maxBytes) {
        return finish({ ok: false, why: 'oversize', detail: `more than ${limits.maxBytes} bytes of output` });
      }
      chunks.push(chunk);
    });
    child.stderr.on('data', (chunk: Buffer) => {
      if (stderr.length < 2000) stderr += chunk.toString('utf8').slice(0, 2000);
    });
    child.on('error', (e) => finish({ ok: false, why: 'spawn', detail: e.message }));
    child.on('close', (code) => {
      if (code === 0) finish({ ok: true, stdout: Buffer.concat(chunks).toString('utf8') });
      else finish({ ok: false, why: 'exit', detail: `exit code ${code}: ${stderr.trim()}` });
    });
  });
}

/** Arguments for a whole-project JSON report; `--coverage` always selects the project schema. */
export function analyzeArgs(root: string): string[] {
  return ['analyze', root, '--coverage', '--format', 'json'];
}

/**
 * Runs the veryn binary on `root`. The report counts as of the moment the run
 * started, so a file saved during the run is shown as stale.
 */
export function commandSource(binary: string, root: string, limits: Omit<RunLimits, 'cwd'>): ReportSource {
  return async (signal) => {
    const asOfMs = Date.now();
    const result = await run(binary, analyzeArgs(root), { ...limits, cwd: root }, signal);
    if (result.ok) return { text: result.stdout, asOfMs, byFileTime: false };
    return { error: `veryn did not produce a report (${result.why}): ${result.detail}`, stale: 'analysis failed' };
  };
}

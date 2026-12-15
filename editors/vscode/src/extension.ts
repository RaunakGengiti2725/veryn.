// Editor glue. All decisions live in report.ts, present.ts and source.ts.

import * as fs from 'node:fs';
import * as path from 'node:path';
import * as vscode from 'vscode';
import { fileText, hoverMarkdown, message, severity, spanOf, staleReason, statusText } from './present';
import type { FileText } from './present';
import { MAX_REPORT_BYTES, parseReport, pathProblem } from './report';
import type { Finding } from './report';
import { NO_REPORT, commandSource, fileSource, readInside, sourceTime } from './source';
import type { ReportSource } from './source';

const MAX_SOURCE_BYTES = 4 * 1024 * 1024;
const RELOAD_DELAY_MS = 150;

interface Shown {
  range: vscode.Range;
  finding: Finding;
  stale: string | undefined;
}

interface Entry {
  findings: Finding[];
  /** The file as read when the report arrived; undefined when it could not be read. */
  text: FileText | undefined;
}

/** What `activate` returns, so a test can drive the extension without the UI. */
export interface Api {
  refresh(): Promise<void>;
  run(): Promise<void>;
}

export function activate(context: vscode.ExtensionContext): Api {
  const diagnostics = vscode.languages.createDiagnosticCollection('veryn');
  const status = vscode.window.createStatusBarItem(vscode.StatusBarAlignment.Left);
  const log = vscode.window.createOutputChannel('veryn');
  status.command = 'veryn.refresh';
  status.show();

  // shortcut: only the first workspace folder is served, extend when multi-root support is asked for.
  let root: string | undefined;
  /** `root` with symbolic links resolved, for checking that a file lies inside it. */
  let realRoot = '';
  let watcher: vscode.Disposable | undefined;

  /** Set while there is nothing to show. */
  let problem: { text: string; quiet: boolean } | undefined = { text: NO_REPORT, quiet: true };
  /** Set while the results on screen are older than a failed attempt to get new ones. */
  let outdated: { reason: string; text: string } | undefined;
  let notes: string[] = [];
  let incomplete: string[] = [];
  let hiddenOpen = 0;
  let asOfMs = 0;
  let byFileTime = false;
  /** A request is in flight. Only the latest request clears it. */
  let running = false;
  let pending: AbortController | undefined;
  let reloadTimer: ReturnType<typeof setTimeout> | undefined;
  /** Findings by report path. */
  const files = new Map<string, Entry>();
  /** What is on screen, by file system path, for the hover. */
  const shown = new Map<string, Shown[]>();

  function renderStatus(): void {
    const s = statusText({
      problem: problem?.text,
      quiet: problem?.quiet,
      running,
      findings: [...files.values()].flatMap((f) => f.findings),
      staleFiles: [...shown.values()].filter((list) => list.some((item) => item.stale)).length,
      notes: outdated ? [outdated.text, ...notes] : notes,
      incomplete,
      hiddenOpen,
      byFileTime,
    });
    status.text = s.text;
    status.tooltip = s.tooltip;
    status.backgroundColor = s.warn ? new vscode.ThemeColor('statusBarItem.warningBackground') : undefined;
  }

  /** Rebuilds one file's diagnostics from the stored findings and the file's current state. */
  function publish(rel: string): void {
    const entry = files.get(rel);
    if (!root || !entry) return;
    const fsPath = path.join(root, rel);
    const file = sourceTime(realRoot, fsPath);
    const dirty = vscode.workspace.textDocuments.some(
      (d) => d.uri.scheme === 'file' && d.uri.fsPath === fsPath && d.isDirty,
    );
    const list = entry.findings.map((finding): Shown => {
      const span = spanOf(entry.text, finding);
      const stale = staleReason({ asOfMs, file, dirty, fits: span.fits, sourceProblem: outdated?.reason });
      return { range: new vscode.Range(span.line, span.start, span.line, span.end), finding, stale };
    });
    shown.set(fsPath, list);
    diagnostics.set(
      vscode.Uri.file(fsPath),
      list.map((s) => {
        const level = severity(s.finding) === 'warning' ? vscode.DiagnosticSeverity.Warning : vscode.DiagnosticSeverity.Information;
        const d = new vscode.Diagnostic(s.range, message(s.finding, s.stale), level);
        d.source = 'veryn';
        if (s.stale) d.tags = [vscode.DiagnosticTag.Unnecessary];
        return d;
      }),
    );
  }

  /** Looks at every file with findings again. */
  function publishAll(): void {
    for (const rel of files.keys()) publish(rel);
    renderStatus();
  }

  function clear(): void {
    files.clear();
    shown.clear();
    diagnostics.clear();
    outdated = undefined;
    notes = [];
    incomplete = [];
    hiddenOpen = 0;
    byFileTime = false;
  }

  /**
   * No new result. With a `stale` reason the earlier findings stay, all
   * marked stale for that reason; otherwise the screen is cleared.
   */
  function fail(text: string, stale?: string): void {
    log.appendLine(text);
    if (stale && files.size) {
      outdated = { reason: stale, text };
    } else {
      clear();
      problem = { text, quiet: text === NO_REPORT };
    }
    publishAll();
  }

  async function readSources(folder: string, findings: readonly Finding[]): Promise<Map<string, Entry>> {
    const next = new Map<string, Entry>();
    for (const finding of findings) {
      let entry = next.get(finding.path);
      if (!entry) {
        const text = await readInside(folder, path.join(folder, finding.path), MAX_SOURCE_BYTES);
        entry = { findings: [], text: text === undefined ? undefined : fileText(text) };
        next.set(finding.path, entry);
      }
      entry.findings.push(finding);
    }
    return next;
  }

  /** Replaces everything on screen with the result of one source. The latest request wins. */
  async function load(source: ReportSource): Promise<void> {
    const folder = root;
    if (!folder) return fail('Open a folder to see veryn results.');
    pending?.abort();
    const mine = (pending = new AbortController());
    running = true;
    renderStatus();
    const event = await source(mine.signal);
    const parsed = 'text' in event ? parseReport(event.text, reportRel()) : undefined;
    const next = parsed?.ok ? await readSources(folder, parsed.findings) : undefined;
    // A newer request started while this one worked: its result, not this one, belongs on screen.
    if (mine.signal.aborted) return;
    running = false;
    if ('error' in event) return fail(event.error, event.stale);
    // An unsupported format clears the screen; a broken report keeps earlier results, marked stale.
    if (parsed && !parsed.ok) return fail(parsed.message, parsed.unsupported ? undefined : 'report unreadable');
    if (!parsed || !next) return;
    clear();
    problem = undefined;
    notes = parsed.notes;
    incomplete = parsed.incomplete;
    hiddenOpen = parsed.hidden.open;
    asOfMs = event.asOfMs;
    byFileTime = event.byFileTime;
    for (const [rel, entry] of next) files.set(rel, entry);
    for (const line of [...incomplete, ...notes]) log.appendLine(line);
    publishAll();
  }

  /** The configured report path relative to the folder, when it is a plain relative path. */
  function reportRel(): string | undefined {
    const rel = vscode.workspace.getConfiguration('veryn').get<string>('reportPath', 'veryn-report.json');
    return pathProblem(rel) ? undefined : rel;
  }

  function reportPath(): string | undefined {
    const rel = reportRel();
    return root && rel ? path.join(root, rel) : undefined;
  }

  async function refresh(): Promise<void> {
    const file = reportPath();
    if (!root || !file) return fail('veryn.reportPath must be a relative path inside the workspace folder.');
    await load(fileSource(root, file, MAX_REPORT_BYTES));
  }

  /** The binary: from user settings only, an absolute path, and only in a trusted workspace. */
  function binary(): string | undefined {
    if (!vscode.workspace.isTrusted) return undefined;
    const value = vscode.workspace.getConfiguration('veryn').inspect<string>('binaryPath')?.globalValue;
    return typeof value === 'string' && path.isAbsolute(value) ? value : undefined;
  }

  async function run(): Promise<void> {
    const bin = binary();
    if (!root || !bin) {
      void vscode.window.showWarningMessage(
        'veryn is not run: set veryn.binaryPath to an absolute path in your user settings and trust this workspace.',
      );
      return;
    }
    const seconds = vscode.workspace.getConfiguration('veryn').get<number>('runTimeoutSeconds', 120);
    const timeoutMs = Math.min(Math.max(Number(seconds) || 120, 1), 3600) * 1000;
    await load(commandSource(bin, root, { timeoutMs, maxBytes: MAX_REPORT_BYTES }));
  }

  /**
   * Re-judges the findings of a file, or of every file below it when it is a
   * folder: a deleted or renamed folder gives one event.
   */
  function recheck(uri: vscode.Uri): void {
    if (!root || uri.scheme !== 'file') return;
    const rel = path.relative(root, uri.fsPath).split(path.sep).join('/');
    let any = false;
    for (const key of files.keys()) {
      if (key === rel || key.startsWith(`${rel}/`)) {
        publish(key);
        any = true;
      }
    }
    if (any) renderStatus();
  }

  /**
   * Something changed on disk or in an editor. The report file is reloaded
   * after a short pause, so a report written in several steps is read once.
   */
  function touched(uri: vscode.Uri): void {
    if (uri.scheme === 'file' && uri.fsPath === reportPath()) {
      clearTimeout(reloadTimer);
      reloadTimer = setTimeout(() => void refresh(), RELOAD_DELAY_MS);
    } else {
      recheck(uri);
    }
  }

  /** Follows the first workspace folder: a new watcher and a fresh start. */
  function setRoot(): void {
    root = vscode.workspace.workspaceFolders?.[0]?.uri.fsPath;
    pending?.abort();
    running = false;
    watcher?.dispose();
    watcher = undefined;
    clear();
    if (!root) return;
    try {
      realRoot = fs.realpathSync(root);
    } catch {
      realRoot = root;
    }
    const w = vscode.workspace.createFileSystemWatcher(new vscode.RelativePattern(root, '**/*'));
    w.onDidChange(touched);
    w.onDidCreate(touched);
    w.onDidDelete(touched);
    watcher = w;
  }

  const hover: vscode.HoverProvider = {
    provideHover(document, position) {
      // Look at the file again first: the watcher may have missed a change.
      recheck(document.uri);
      const hits = (shown.get(document.uri.fsPath) ?? []).filter((s) => s.range.contains(position));
      if (!hits.length) return undefined;
      const text = new vscode.MarkdownString(
        hits.map((s) => hoverMarkdown(s.finding, s.stale, byFileTime)).join('\n\n---\n\n'),
      );
      text.isTrusted = false;
      text.supportHtml = false;
      return new vscode.Hover(text);
    },
  };

  setRoot();
  context.subscriptions.push(
    diagnostics,
    status,
    log,
    vscode.languages.registerHoverProvider({ scheme: 'file' }, hover),
    vscode.commands.registerCommand('veryn.refresh', refresh),
    vscode.commands.registerCommand('veryn.run', run),
    vscode.workspace.onDidChangeTextDocument((e) => touched(e.document.uri)),
    vscode.workspace.onDidSaveTextDocument((document) => {
      touched(document.uri);
      const on = vscode.workspace.getConfiguration('veryn').get<boolean>('runOnSave', false);
      if (on && binary() && document.uri.fsPath !== reportPath()) void run();
    }),
    // File watching can miss changes (excluded folders, network drives). Files are looked at
    // again whenever a result is about to be read: on return to the window, on switching to a
    // file, and on hover. No timer is needed for a result nobody is looking at.
    vscode.window.onDidChangeWindowState((state) => {
      if (state.focused) publishAll();
    }),
    vscode.window.onDidChangeActiveTextEditor((editor) => {
      if (editor) recheck(editor.document.uri);
    }),
    vscode.workspace.onDidChangeWorkspaceFolders(() => {
      setRoot();
      void refresh();
    }),
    vscode.workspace.onDidChangeConfiguration((e) => {
      if (e.affectsConfiguration('veryn.reportPath')) void refresh();
    }),
    {
      dispose: () => {
        pending?.abort();
        clearTimeout(reloadTimer);
        watcher?.dispose();
      },
    },
  );
  void refresh();
  return { refresh, run };
}

export function deactivate(): void {}

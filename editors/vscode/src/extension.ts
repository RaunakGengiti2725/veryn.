// Editor glue. All decisions live in report.ts, present.ts and source.ts.

import * as fs from 'node:fs';
import * as path from 'node:path';
import * as vscode from 'vscode';
import { freshness, hoverMarkdown, message, severity, spanOf, splitLines, statusText } from './present';
import type { Freshness } from './present';
import { MAX_REPORT_BYTES, parseReport, pathProblem } from './report';
import type { Finding } from './report';
import { commandSource, fileSource, readBounded } from './source';
import type { ReportSource } from './source';

const MAX_SOURCE_BYTES = 4 * 1024 * 1024;

interface Shown {
  range: vscode.Range;
  finding: Finding;
  fresh: Freshness;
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
  const root = vscode.workspace.workspaceFolders?.[0]?.uri.fsPath;

  let problem: string | undefined = 'No veryn report loaded yet.';
  let notes: string[] = [];
  let asOfMs = 0;
  let running = 0;
  let pending: AbortController | undefined;
  /** Findings and the file's lines as read when the report arrived, by report path. */
  const files = new Map<string, { findings: Finding[]; lines: string[] | undefined }>();
  /** What is on screen, by file system path, for the hover. */
  const shown = new Map<string, Shown[]>();

  function renderStatus(): void {
    const stale = [...shown.values()].filter((list) => list.some((s) => s.fresh !== 'fresh')).length;
    const findings = [...files.values()].flatMap((f) => f.findings);
    const s = statusText({ problem, running: running > 0, findings, staleFiles: stale, notes });
    status.text = s.text;
    status.tooltip = s.tooltip;
    status.backgroundColor = s.warn ? new vscode.ThemeColor('statusBarItem.warningBackground') : undefined;
  }

  /** Rebuilds one file's diagnostics from the stored findings and the file's current state. */
  function publish(rel: string): void {
    const entry = files.get(rel);
    if (!root || !entry) return;
    const fsPath = path.join(root, rel);
    let fileMtimeMs: number | undefined;
    try {
      fileMtimeMs = fs.statSync(fsPath).mtimeMs;
    } catch {
      fileMtimeMs = undefined;
    }
    const dirty = vscode.workspace.textDocuments.some((d) => d.uri.fsPath === fsPath && d.isDirty);
    const list = entry.findings.map((finding): Shown => {
      const span = spanOf(entry.lines, finding);
      const fresh = freshness({ asOfMs, fileMtimeMs, dirty, fits: span.fits });
      return { range: new vscode.Range(span.line, span.start, span.line, span.end), finding, fresh };
    });
    shown.set(fsPath, list);
    diagnostics.set(
      vscode.Uri.file(fsPath),
      list.map((s) => {
        const level = severity(s.finding) === 'warning' ? vscode.DiagnosticSeverity.Warning : vscode.DiagnosticSeverity.Information;
        const d = new vscode.Diagnostic(s.range, message(s.finding, s.fresh), level);
        d.source = 'veryn';
        if (s.fresh !== 'fresh') d.tags = [vscode.DiagnosticTag.Unnecessary];
        return d;
      }),
    );
    renderStatus();
  }

  function fail(text: string): void {
    problem = text;
    notes = [];
    files.clear();
    shown.clear();
    diagnostics.clear();
    log.appendLine(text);
    renderStatus();
  }

  /** Replaces everything on screen with the result of one source. */
  async function load(source: ReportSource): Promise<void> {
    if (!root) return fail('Open a folder to see veryn results.');
    pending?.abort();
    const mine = (pending = new AbortController());
    running += 1;
    renderStatus();
    const event = await source(mine.signal);
    running -= 1;
    if (mine.signal.aborted) return renderStatus();
    if ('error' in event) return fail(event.error);
    const parsed = parseReport(event.text);
    if (!parsed.ok) return fail(parsed.message);
    const next = new Map<string, { findings: Finding[]; lines: string[] | undefined }>();
    for (const finding of parsed.findings) {
      let entry = next.get(finding.path);
      if (!entry) {
        const text = await readBounded(path.join(root, finding.path), MAX_SOURCE_BYTES);
        entry = { findings: [], lines: text === undefined ? undefined : splitLines(text) };
        next.set(finding.path, entry);
      }
      entry.findings.push(finding);
    }
    if (mine.signal.aborted) return renderStatus();
    problem = undefined;
    notes = parsed.notes;
    asOfMs = event.asOfMs;
    files.clear();
    shown.clear();
    diagnostics.clear();
    for (const [rel, entry] of next) files.set(rel, entry);
    for (const note of notes) log.appendLine(note);
    for (const rel of files.keys()) publish(rel);
    renderStatus();
  }

  function reportPath(): string | undefined {
    const rel = vscode.workspace.getConfiguration('veryn').get<string>('reportPath', 'veryn-report.json');
    return root && !pathProblem(rel) ? path.join(root, rel) : undefined;
  }

  async function refresh(): Promise<void> {
    const file = reportPath();
    if (!root || !file) return fail('veryn.reportPath must be a relative path inside the workspace folder.');
    await load(fileSource(root, file, MAX_REPORT_BYTES));
  }

  /** The binary path comes from user settings only, and only in a trusted workspace. */
  function binary(): string | undefined {
    if (!vscode.workspace.isTrusted) return undefined;
    return vscode.workspace.getConfiguration('veryn').inspect<string>('binaryPath')?.globalValue || undefined;
  }

  async function run(): Promise<void> {
    const bin = binary();
    if (!root || !bin) {
      void vscode.window.showWarningMessage(
        'veryn is not run: set veryn.binaryPath in your user settings and trust this workspace.',
      );
      return;
    }
    const seconds = vscode.workspace.getConfiguration('veryn').get<number>('runTimeoutSeconds', 120);
    const timeoutMs = Math.min(Math.max(Number(seconds) || 120, 1), 3600) * 1000;
    await load(commandSource(bin, root, { timeoutMs, maxBytes: MAX_REPORT_BYTES }));
  }

  function relative(uri: vscode.Uri): string | undefined {
    if (!root || uri.scheme !== 'file') return undefined;
    return path.relative(root, uri.fsPath).split(path.sep).join('/');
  }

  /** A file changed on disk or in an editor: reload if it is the report, else re-judge its findings. */
  function touched(uri: vscode.Uri): void {
    if (uri.fsPath === reportPath()) void refresh();
    else {
      const rel = relative(uri);
      if (rel !== undefined) publish(rel);
    }
  }

  const hover: vscode.HoverProvider = {
    provideHover(document, position) {
      const hits = (shown.get(document.uri.fsPath) ?? []).filter((s) => s.range.contains(position));
      if (!hits.length) return undefined;
      const text = new vscode.MarkdownString(hits.map((s) => hoverMarkdown(s.finding, s.fresh)).join('\n\n---\n\n'));
      text.isTrusted = false;
      text.supportHtml = false;
      return new vscode.Hover(text);
    },
  };

  context.subscriptions.push(diagnostics, status, log);
  if (root) {
    const watcher = vscode.workspace.createFileSystemWatcher(new vscode.RelativePattern(root, '**/*'));
    watcher.onDidChange(touched);
    watcher.onDidCreate(touched);
    watcher.onDidDelete(touched);
    context.subscriptions.push(watcher);
  }
  context.subscriptions.push(
    vscode.languages.registerHoverProvider({ scheme: 'file' }, hover),
    vscode.commands.registerCommand('veryn.refresh', refresh),
    vscode.commands.registerCommand('veryn.run', run),
    vscode.workspace.onDidChangeTextDocument((e) => touched(e.document.uri)),
    vscode.workspace.onDidSaveTextDocument((document) => {
      touched(document.uri);
      const on = vscode.workspace.getConfiguration('veryn').get<boolean>('runOnSave', false);
      if (on && binary() && document.uri.fsPath !== reportPath()) void run();
    }),
    vscode.workspace.onDidChangeConfiguration((e) => {
      if (e.affectsConfiguration('veryn.reportPath')) void refresh();
    }),
    { dispose: () => pending?.abort() },
  );
  void refresh();
  return { refresh, run };
}

export function deactivate(): void {}

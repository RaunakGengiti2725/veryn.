// The small part of the editor API that the extension uses, for running it under node:test.

type Listener<T> = (value: T) => void;

class Emitter<T> {
  private readonly listeners: Listener<T>[] = [];
  readonly event = (listener: Listener<T>): { dispose(): void } => {
    this.listeners.push(listener);
    return { dispose: () => {} };
  };
  fire(value: T): void {
    for (const listener of this.listeners) listener(value);
  }
}

export class Position {
  constructor(readonly line: number, readonly character: number) {}
}

export class Range {
  readonly start: Position;
  readonly end: Position;
  constructor(startLine: number, startCharacter: number, endLine: number, endCharacter: number) {
    this.start = new Position(startLine, startCharacter);
    this.end = new Position(endLine, endCharacter);
  }
  contains(p: Position): boolean {
    return p.line === this.start.line && p.character >= this.start.character && p.character <= this.end.character;
  }
}

export class Uri {
  private constructor(readonly scheme: string, readonly fsPath: string) {}
  static file(fsPath: string): Uri {
    return new Uri('file', fsPath);
  }
  /** Test helper: the same path under another scheme, like a source-control view of a file. */
  static other(scheme: string, fsPath: string): Uri {
    return new Uri(scheme, fsPath);
  }
}

export enum DiagnosticSeverity {
  Error,
  Warning,
  Information,
  Hint,
}
export enum DiagnosticTag {
  Unnecessary = 1,
}
export enum StatusBarAlignment {
  Left = 1,
}

export class Diagnostic {
  source?: string;
  tags?: DiagnosticTag[];
  constructor(readonly range: Range, readonly message: string, readonly severity: DiagnosticSeverity) {}
}

export class MarkdownString {
  isTrusted: boolean | undefined = undefined;
  supportHtml: boolean | undefined = undefined;
  constructor(readonly value: string) {}
}

export class Hover {
  constructor(readonly contents: MarkdownString) {}
}

export class ThemeColor {
  constructor(readonly id: string) {}
}

export class RelativePattern {
  constructor(readonly base: string, readonly pattern: string) {}
}

export interface Document {
  uri: Uri;
  isDirty: boolean;
}

/** Everything a test can set or read. */
export const state = {
  folder: '',
  trusted: true,
  userSettings: {} as Record<string, unknown>,
  workspaceSettings: {} as Record<string, unknown>,
  documents: [] as Document[],
  diagnostics: new Map<string, Diagnostic[]>(),
  status: { text: '', tooltip: '', backgroundColor: undefined as ThemeColor | undefined, command: '', show() {}, dispose() {} },
  warnings: [] as string[],
  log: [] as string[],
  hover: undefined as { provideHover(document: Document, position: Position): Hover | undefined } | undefined,
  changed: new Emitter<{ document: Document }>(),
  saved: new Emitter<Document>(),
  fileChanged: new Emitter<Uri>(),
  fileDeleted: new Emitter<Uri>(),
  windowState: new Emitter<{ focused: boolean }>(),
  foldersChanged: new Emitter<void>(),
};

export const languages = {
  createDiagnosticCollection: () => ({
    set: (uri: Uri, list: Diagnostic[]) => void state.diagnostics.set(uri.fsPath, list),
    clear: () => state.diagnostics.clear(),
    dispose: () => {},
  }),
  registerHoverProvider: (_selector: unknown, provider: typeof state.hover) => {
    state.hover = provider;
    return { dispose: () => {} };
  },
};

export const window = {
  createStatusBarItem: () => state.status,
  createOutputChannel: () => ({ appendLine: (line: string) => void state.log.push(line), dispose: () => {} }),
  showWarningMessage: async (text: string) => void state.warnings.push(text),
  onDidChangeWindowState: state.windowState.event,
  onDidChangeActiveTextEditor: () => ({ dispose: () => {} }),
};

export const commands = {
  registerCommand: () => ({ dispose: () => {} }),
};

export const workspace = {
  get workspaceFolders() {
    return state.folder ? [{ uri: Uri.file(state.folder) }] : undefined;
  },
  get isTrusted() {
    return state.trusted;
  },
  get textDocuments() {
    return state.documents;
  },
  // Like the editor, a machine-scoped setting is not read from the workspace.
  getConfiguration: (section: string) => ({
    get: <T>(key: string, fallback: T): T =>
      (state.workspaceSettings[`${section}.${key}`] ?? state.userSettings[`${section}.${key}`] ?? fallback) as T,
    inspect: (key: string) => ({
      globalValue: state.userSettings[`${section}.${key}`],
      workspaceValue: state.workspaceSettings[`${section}.${key}`],
    }),
  }),
  createFileSystemWatcher: () => ({
    onDidChange: state.fileChanged.event,
    onDidCreate: state.fileChanged.event,
    onDidDelete: state.fileDeleted.event,
    dispose: () => {},
  }),
  onDidChangeTextDocument: state.changed.event,
  onDidSaveTextDocument: state.saved.event,
  onDidChangeConfiguration: () => ({ dispose: () => {} }),
  onDidChangeWorkspaceFolders: state.foldersChanged.event,
};

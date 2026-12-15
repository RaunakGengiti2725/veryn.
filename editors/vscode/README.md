# veryn for VS Code

Shows the results of `veryn analyze` in the editor. It is not published
anywhere: build it from this folder.

## What it shows

- **Diagnostics.** One per finding in the report, on the reported line. A
  result that counts as passing (`EstablishedUnderModel`,
  `BoundedCheckCompleted`) is an Information entry. Everything else is a
  Warning and its message ends in "(not a pass)". This matches the CLI's
  `--format gcc` view, which prints notes for the two passing classes and
  warnings for the rest.
- **Unknown stays Unknown.** An `Unknown` result is shown with its named
  reasons, for example `Unknown(DynamicCall)`. The same holds for located
  unknown observations, unmodeled sinks, syntax-only sinks, unmatched calls on
  the shared route, a failed shared file and files that were skipped or only
  partly covered (`CoverageGap(...)`). None of them is ever shown as a pass. A
  state this extension does not recognise is shown as unrecognised and is not
  a pass either.
- **Hover.** Over a diagnostic: the requirement, the evidence items (checker,
  assumptions, bounds, fact origins, path steps, near misses, unknown causes,
  uncertainty that reached the finding), the obligation ID and a suggested fix.
  The report has no fix text of its own. As `veryn explain` does, the hover
  restates the requirement as advice for `StaticCandidate`,
  `ReproducedViolation` and `ReproducedRegression` and gives no advice for
  other states.
- **Status bar.** `veryn: 1 open, 1 unknown, 1 passing`, with `STALE in N
  files` in front when results are stale, `incomplete` when report entries were
  refused or cut, and `no result` when there is no usable report. The tooltip
  gives the reason. Clicking reloads the report. An empty list never means the
  code passed.

## Where the report comes from

1. **A report file** (default). The extension reads `veryn.reportPath` in the
   first workspace folder and reloads when that file changes. Write it with:

   ```sh
   veryn analyze . --coverage --format json > veryn-report.json
   ```

   Both report formats are read: `veryn.analysis/0` (deep report) and
   `veryn.analysis/1` (project report). Any other `schema` value gives one
   message in the status bar and no diagnostics.

2. **Running the binary** (optional). When `veryn.binaryPath` is set, the
   command "veryn: Run analysis now" runs
   `veryn analyze <folder> --coverage --format json` and shows its output. With
   `veryn.runOnSave` it also runs after every save. The program is started with
   an argument list and no shell, is stopped after `veryn.runTimeoutSeconds`,
   is stopped if it prints more than 32 MiB, and is stopped when a newer request
   replaces it. Its output is kept in memory and never written to disk.

Whichever result arrives last is the one on screen. Both paths sit behind one
function type, `ReportSource` in `src/source.ts`; a daemon client can be added
there later as a third source.

## Settings

| Setting | Default | Meaning |
| --- | --- | --- |
| `veryn.reportPath` | `veryn-report.json` | Report file, relative to the first workspace folder. A path that is absolute, contains `..` or resolves through a link to somewhere outside the folder is refused. |
| `veryn.binaryPath` | empty | The veryn binary. Machine scope: read from user settings only. |
| `veryn.runOnSave` | `false` | Run the binary after each save. |
| `veryn.runTimeoutSeconds` | `120` | Time limit for one run, between 1 and 3600. |

## How staleness works

A finding is fresh only while nothing suggests that its file differs from what
was analysed. It is stale, and says why, when any of these holds:

- the file has unsaved edits in an editor (`unsaved edits`), from the first
  keystroke; undoing back to the saved text clears this;
- the file on disk is newer than the report (`file changed after the
  analysis`). For a report file "the report" means the file's modification
  time. For a run of the binary it means the moment the run started, so a save
  during the run counts as newer;
- the file no longer exists (`file is missing`);
- the reported line or column does not exist in the file, or the file could not
  be read (`position not found in the file`).

A stale diagnostic keeps its place, gets a `[stale: reason]` prefix and is
drawn faded, and the status bar shows `STALE`. Stale results stay until a newer
report arrives; a new report replaces everything, and a report that cannot be
used clears everything.

## Untrusted input

A report can be committed to a repository, so it is treated as untrusted data.

- The file size is checked before reading (32 MiB limit) and the read itself is
  bounded.
- Every field is type-checked. A report whose top-level shape is wrong is
  refused whole. A single bad entry is refused and counted; the status bar then
  says `incomplete` and the tooltip and the "veryn" output channel name the
  entry.
- A path that is absolute, has a drive prefix, a backslash, an empty, `.` or
  `..` segment, or control characters is refused. No file outside the workspace
  folder is touched because of a report.
- At most 5000 findings are shown; the rest are counted in a note. Strings are
  cut at 300 characters, and control and text-direction characters are written
  as visible escapes.
- Hover text is untrusted Markdown: HTML is off, links to commands are off, and
  every punctuation character from the report is escaped, so report text cannot
  form a link or markup.
- Nothing named in a report is ever executed.

Workspace trust: in an untrusted workspace the extension only reads the report
file. It never starts a program. `veryn.binaryPath` is never taken from
workspace settings, trusted or not.

There is no telemetry and no network access. A test fails if the sources or the
built files mention a network or telemetry API.

## Limits

- Only the first workspace folder is served.
- The report gives one position per finding, so a diagnostic runs from that
  position to the end of the line.
- Staleness uses file times and editor state, not content hashes. The report
  carries one digest for the whole captured project (`inputs.snapshot`,
  `inputs.project_digest`) and none per file, so the extension cannot check a
  single file against it. A file changed within the same millisecond as the
  report, or changed and then given an older time, is not noticed.
- Files changed outside VS Code are noticed through the editor's file watcher,
  which skips folders listed in `files.watcherExclude`.
- A report file is trusted to describe this folder. A report made for another
  checkout is only caught when its positions do not fit.
- Skipped files in a nested deep report and non-source files are not shown.
- Stopping a run kills the started process, not processes it started itself.
- The extension has been run under tests with a stand-in for the editor API,
  not yet inside a real VS Code window.

## Build and test

Needs Node.js 20 or newer and npm. There are no runtime dependencies. The
development dependencies are pinned exactly in `package.json` and
`package-lock.json`.

```sh
cd editors/vscode
npm ci --ignore-scripts
npm run check   # type check only
npm test        # compile to out/, then run the tests with node:test
```

To try it, open this folder in VS Code and start "Run Extension" on
`out/src/extension.js` (Run and Debug, "VS Code Extension Development").

## Licence

MIT OR Apache-2.0, the same as the rest of the repository. See
[`LICENSE-MIT`](../../LICENSE-MIT) and [`LICENSE-APACHE`](../../LICENSE-APACHE)
at the repository root.

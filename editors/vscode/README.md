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
  the shared route and a failed shared file. A state this extension does not
  recognise is shown as unrecognised. None of these is ever shown as a pass.
- **Coverage gaps.** What the analyzer did not look at is shown too:
  - on the file (`CoverageGap(...)`, a Warning on line 1): functions whose
    coverage is `Partial` or `Unknown`, files the deep analysis skipped, files
    whose row in a project report is not `indexed`, and files with sink sites
    that were not analysed. A skipped or partial file gets this entry only when
    nothing else that is not a pass is reported for it, and a file the shared
    route produced a report for is not called skipped;
  - in the status bar (`incomplete`, with the reasons in the tooltip and in the
    "veryn" output channel): excluded directories, counts that are a lower
    bound, no policy, sink sites that were not analysed, no deep analysis, a
    report that lists no analysed files, and report entries that were refused
    or cut.
  - Files of unknown language (for example `policy.toml` or a JSON file),
    non-source files and guard calls seen by syntax only are counted in the
    tooltip. They do not get a diagnostic each and do not make the result
    `incomplete`. The report file itself is never reported.
- **Hover.** Over a diagnostic: the requirement, the evidence items (checker,
  assumptions, bounds, fact origins, path steps, near misses, unknown causes,
  uncertainty that reached the finding), the obligation ID and a suggested fix.
  The report has no fix text of its own. As `veryn explain` does, the hover
  restates the requirement as advice for `StaticCandidate`,
  `ReproducedViolation` and `ReproducedRegression` and gives no advice for
  other states.
- **Status bar.** For example
  `veryn: 1 open, 1 unknown, 1 passing (report file, freshness by file time)`.
  `STALE in N files` comes first when results are stale, `(+N not shown)`
  follows the counts when the size limit hid results that are not passes,
  `incomplete` is added when something was not covered, and the text is
  `no result` when a report cannot be used and `no report` when there is none.
  The tooltip gives the reasons. Clicking reloads the report. An empty list
  never means the code passed.

The extension starts when the first workspace folder contains `policy.toml` or
`veryn-report.json`, or when one of its two commands is run. In other windows
it does nothing.

## Where the report comes from

1. **A report file** (default). The extension reads `veryn.reportPath` in the
   first workspace folder and reloads shortly after that file changes. Write it
   with:

   ```sh
   veryn analyze . --coverage --format json > veryn-report.json
   ```

   Both report formats are read: `veryn.analysis/0` (deep report) and
   `veryn.analysis/1` (project report). Any other `schema` value gives one
   message in the status bar and no diagnostics.

   A report kept inside the analysed folder is itself listed by the next run of
   the analyzer (as a file of unknown language). The extension leaves the
   report file out of everything it shows.

2. **Running the binary** (optional). When `veryn.binaryPath` is set, the
   command "veryn: Run analysis now" runs
   `veryn analyze <folder> --coverage --format json` and shows its output. With
   `veryn.runOnSave` it also runs after every save. The program is started with
   an argument list and no shell, is stopped after `veryn.runTimeoutSeconds`,
   is stopped if it prints more than 32 MiB, and is stopped when a newer request
   replaces it. It inherits the environment of the editor. Its output is kept
   in memory and never written to disk.

The latest request wins: a result that arrives after a newer request was made
is dropped. Both paths sit behind one function type, `ReportSource` in
`src/source.ts`; a daemon client can be added there later as a third source.

When a run fails, or a report file is half written or unreadable, the results
already on screen stay, all marked stale with the reason (`analysis failed`,
`report unreadable`). A report with an unsupported schema, or a deleted report
file, clears the screen.

## Settings

| Setting | Default | Meaning |
| --- | --- | --- |
| `veryn.reportPath` | `veryn-report.json` | Report file, relative to the first workspace folder. A path that is absolute, contains `..`, resolves through a link to somewhere outside the folder, or is not a regular file is refused. |
| `veryn.binaryPath` | empty | Absolute path of the veryn binary. A relative path is refused. Machine scope: read from user settings only. |
| `veryn.runOnSave` | `false` | Run the binary after each save. |
| `veryn.runTimeoutSeconds` | `120` | Time limit for one run, between 1 and 3600. |

## How staleness works

A finding is stale, and says why, when any of these holds:

- the latest attempt to get a report failed (`analysis failed`,
  `report unreadable`);
- the file no longer exists (`file is missing`), also when its folder was
  deleted or renamed;
- the file resolves to somewhere outside the folder or is not a regular file
  (`file cannot be read`); such a file is never opened;
- the file has unsaved edits in an editor (`unsaved edits`), from the first
  keystroke; undoing back to the saved text clears this;
- the file on disk is as new as the report or newer (`file changed after the
  analysis`);
- the reported position cannot be found or trusted in the file (`position not
  found in the file`): the line or column does not exist, the file could not be
  read, or the file contains a line break other than LF or CR LF. The analyzer
  and the editor count lines differently for a lone CR, U+2028, U+2029 and
  U+0085, depending on the language, so positions in such a file are not
  mapped.

A stale diagnostic keeps its place, gets a `[stale: reason]` prefix and is
drawn faded, and the status bar shows `STALE`. Stale results stay until a newer
report arrives.

**What "the report" time means, and its limit.**

- For a run of the binary it is the moment the run started. A save during the
  run is therefore stale. This is sound as long as the clock and the file times
  agree.
- For a report file it is the file's modification time, which is when the
  analysis *ended*. The report has no start time and no digest per file. A file
  saved while the analysis was running is older than the report and cannot be
  told apart from a file that was analysed as it is. For this reason results
  from a report file are never presented as verified: the status bar always
  ends in `(report file, freshness by file time)` in the warning colour, and
  every hover says that freshness is judged by file times only.
- In both cases a file whose content changed while its time stayed older than
  the report (a restored backup, `cp -p`, `rsync -t`) is not noticed, unless
  the position no longer fits.
- The report's digests (`inputs.snapshot`, `inputs.project_digest`) are BLAKE3
  hashes over the analyzer's own manifest of the captured project. They are not
  recomputed here: Node has no BLAKE3, and the manifest depends on the
  analyzer's capture rules. A digest per file in the report would remove this
  limit.

Files are looked at again when they change on disk or in an editor, and also
when the window regains focus, when the active editor changes and when a hover
is shown, so a change the file watcher missed does not stay hidden once someone
looks at the result.

## Untrusted input

A report can be committed to a repository, so it is treated as untrusted data.

- The report must be a regular file inside the folder, also after links are
  resolved. Its size is checked before reading (32 MiB limit) and the read is
  bounded.
- A source file named by a report is examined only when it resolves to a
  regular file inside the folder. Otherwise it is not opened and its findings
  are stale (`file cannot be read`). A named pipe is never opened.
- Every field is type-checked. A report whose top-level shape is wrong is
  refused whole. A single bad entry is refused and counted; the status bar then
  says `incomplete` and the tooltip names the entry.
- A path that is absolute, has a backslash, an empty, `.` or `..` segment, or
  control characters is refused. On Windows a drive prefix is refused too.
- At most 5000 findings are shown. Results that are not passes are kept first
  and passing ones are dropped first. If results that are not passes had to be
  dropped, the status bar shows `(+N not shown)` and `incomplete`. Strings are
  cut at 300 characters, and control and text-direction characters are written
  as visible escapes. Exact repeats are merged and counted.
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
- Freshness rests on file times, with the limits described above.
- A report file is trusted to describe this folder. A report made for another
  checkout is only caught when its positions do not fit.
- Findings in a file with unusual line breaks are shown as stale instead of
  being mapped.
- A project report whose configured path is not the default starts the
  extension only if `policy.toml` is at the folder root, or after a command.
- Stopping a run kills the started process and stops reading its output; a
  process that it started itself is not killed.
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

The tests need a POSIX shell for the cases that start a program or make a
link or a pipe; those cases are skipped on Windows.

To try it, open this folder in VS Code and start "Run Extension" on
`out/src/extension.js` (Run and Debug, "VS Code Extension Development").

### Test reports

The JSON files in `test/fixtures/` are real output of the analyzer, in its
compact form. To make them again, from the repository root with a built
`veryn` on the path:

```sh
F=editors/vscode/test/fixtures
veryn analyze fixtures/ts/cp01_workspace_family --coverage --format json > $F/cp01_workspace_family.project.json
veryn analyze fixtures/ts/f03_alt_branch_join --coverage --format json > $F/f03_alt_branch_join.project.json
veryn analyze fixtures/ts/u_parse_error_fatal --format json > $F/u_parse_error_fatal.deep.json
veryn analyze fixtures/ts/u_parse_error_fatal --coverage --format json > $F/u_parse_error_fatal.project.json
veryn analyze fixtures/universal/mixed --coverage --format json > $F/mixed.project.json
veryn analyze fixtures/route-promote/f01_py --coverage --format json > $F/route_promote_f01_py.project.json
```

`multibyte`, `bom` and `linesep` each pair a report with the one source file
it was made from. For each, make a folder holding
`fixtures/ts/f01_login_vs_admin/policy.toml` and the `.workspace.ts.txt` file
as `src/workspace.ts`, then run `veryn analyze <folder> --format json`.

## Licence

MIT OR Apache-2.0, the same as the rest of the repository. See
[`LICENSE-MIT`](../../LICENSE-MIT) and [`LICENSE-APACHE`](../../LICENSE-APACHE)
at the repository root.

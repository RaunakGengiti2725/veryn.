# Read cold diagnostics

Run `veryn analyze <dir> --format gcc` or `veryn analyze <dir> --format=gcc`
to get one diagnostic per line. This view uses the same report as
`--format json` and `--format summary`. Use `--format=json --pretty` for
the full evidence, including assumptions and witnesses.

For example, run `veryn analyze fixtures/ts/cp01_workspace_family --format gcc`
from the repository root. The first line identifies an obligation:

```text
src/workspace.ts:27:9: warning: veryn Unknown(DynamicCall) id=b3:0eff03c9d068669e1709d04ee6fab925f8620addc818de6b0611296930d4974a
```

## Match a diagnostic to the report

Each obligation has the form `path:line:column: severity: veryn CLASS id=ID`.
Lines and UTF-8 byte columns start at one. Match `ID` to the task ID in JSON.
Obligations follow report order, not source order. Each line ends in LF.

`EstablishedUnderModel` and `BoundedCheckCompleted` are notes.
`StaticCandidate`, `Unknown`, `Conflict`, `Unresolved`, `ReproducedViolation`
and `ReproducedRegression` are warnings. `Unknown` lists the causes in report
order, separated by commas inside parentheses.

After the obligations, the view lists located unknown observations, then
unmodeled sinks, in inventory order. These warnings have no task ID. For
example, the dynamic call at line 26 is a separate observation from the
obligation at line 27:

```text
src/workspace.ts:26:9: warning: veryn UnknownObservation(DynamicCall)
```

An unmodeled sink has the message `veryn UnmodeledSink`. A gap without a
location contributes to the totals without a made-up line or column.

## Check coverage

The last line of the example reads:

```text
veryn: note: coverage files=3 skipped=0 excluded_dirs=0 partial=1 unknown_functions=0 unknown_observations=1 unmodeled_sinks=0 obligations=3
```

`files` counts analyzed files. `skipped` counts skipped files and
`excluded_dirs` counts excluded directories. `partial` counts functions with
partial coverage. `unknown_functions` counts functions in the unknown
inventory. `unknown_observations` includes observations without locations.
The final two counts cover all unmodeled sinks and all obligations.
Zero obligations do not establish that the code passed a check.

## Paths and exit codes

Paths are repository-relative UTF-8. Spaces stay literal. Percent signs,
colons, control characters, Unicode line and paragraph separators, and
directional controls use uppercase `%HH` escapes for each UTF-8 byte.
For example, `a:1%20.ts` becomes `a%3A1%2520.ts`. Split the location fields
before decoding the path once. An editor that treats escapes literally may
not open the file.

Exit status 0 means the command wrote a report, even with warnings. Capture
or analysis errors return 1. Invalid arguments, including `--pretty` with
GCC output, return 64. Status 2 is reserved. This format does not configure
an editor or provide grouping, SARIF, or revision tracking.

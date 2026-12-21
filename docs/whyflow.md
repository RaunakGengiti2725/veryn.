# View a saved report with WhyFlow

Use `veryn view` to trace an obligation from its entrypoint to its sink.
Both views read `veryn.analysis/0` JSON without rerunning analysis.
Both views also read `veryn.analysis/1` project reports.

From the repository root, try the saved workspace example:

```sh
veryn view fixtures/ts/cp01_workspace_family/expected.json --out workspace.svg
```

To switch between two reports in a browser, put the newer one first:

```sh
veryn view after.json --before before.json --out comparison.html
```

The page opens on **After**. Select **Before** to see the earlier report.
Each diagram has its own layout. A change in position alone does not
indicate a change in state. The page needs no scripts or network access.
An SVG shows only the newer report, even if you supply `--before`.

## Read the diagram

Follow a line from left to right. Hover over a box to read its full label
or a line to see the obligation ID and recorded state. For `Unknown`, the
title also lists the reported causes.

- **Entrypoint** identifies the root of the reported slice.
- **Guard / assumption** lists recorded guard facts in solid boxes.
  Dashed assumption boxes show the reported check result or `unchecked`.
  A near miss does not count as a guard and does not appear here.
  A line through `no guard data in this report` means the obligation
  has neither recorded guard facts nor assumptions.
- **Sink** identifies the call by its location and callee hint.

Use the legend to match line patterns to states. `Observed` covers both
reproduced regressions and reproduced violations. The line title distinguishes
them. A dotted `Convention` line is advisory and runs beside the state line.
An unfamiliar state appears as `Unknown` with the label `unrecognized state`.

In the SVG source, the description (`<desc>`) follows the root `<title>`.
It counts displayed cards and obligations in this drawing, not project-wide
totals. Each obligation ID counts once, even if it has several paths.
Paths that share a card reuse it, so it counts once. The count excludes
the `no guard data in this report` placeholder. With no obligations, the
description adds "There is no guard data in this report."
For project reports, the coverage summary follows these counts.

## Project reports in SVG

The SVG header shows the same coverage summary as the 3D view. When the
report includes a shared section, its counts appear on a second line.
The SVG shows results for Python, JavaScript and TSX files with their own
states. Calls without a result and files whose analysis failed appear as
dashed `Unknown` cards with the recorded cause.

Syntax-only sinks appear in the sink lane as dashed
`Unknown (UnsupportedLanguage)` cards with no edges. When no deep analysis
ran, the guard lane shows a no-data card. The SVG displays line separators
and bidirectional control characters in report text as spaces.

## 3D view

You can compare reports from either schema. For each project report, the
header shows coverage, policy status, and counts of syntax-only sinks,
unanalyzed sink sites, and syntax guards. If no deep analysis ran, the
header says so. Partial coverage means the map may omit paths.

Syntax-only sinks appear as `Unknown (UnsupportedLanguage)` without edges.
Select one to see its language, callee, and location. The map counts syntax
guards but does not draw them as protection.

The 3D map shows results for Python, JavaScript and TSX files alongside
the others, each with its own state. Sinks without a result appear as
`Unknown` with the recorded cause. If analysis fails for a file, the map
shows a separate `Unknown` node for that file and marks coverage partial.
The viewer rejects a malformed `shared` section with exit code `2`.

To explore the paths on a rotating map, write an HTML file with `--3d`:

```sh
veryn view after.json --before before.json --3d --out map.html
```

Entrypoints sit above guards and assumptions. Sinks sit below them. Drag
to rotate, scroll to zoom, and select a node to read its full label and
the recorded states of its paths. With the map in focus, use Left and
Right to select nodes, Up and Down to rotate, and `+` and `-` to zoom.

These keys and scrolling work on their own, and you can use Shift to
type `+`. If you hold Ctrl, Command or Alt while pressing any of these
keys or scrolling, the map leaves the input to the browser.

If two nodes have the same caption, select each one to see its full
single-line label in the details panel. The canvas shows labels of up to
25 Unicode scalar values in full. For longer labels, it shows the first
22 followed by three ASCII periods (`...`). This can split an emoji
between its code points.

At the first node, **Previous node** takes you to the last. At the last
node, **Next node** takes you back to the first. **Reset view** restores
the original rotation and zoom without changing your selection or filters.

Select a node to inspect each obligation on its paths. `check` shows the
requirement predicate, falling back to the stable requirement when needed.
`evidence` lists each recorded evidence class and checker in report order.
For observed and possible findings, `hint` suggests where to check the
action and resource between the entrypoint and the site. The hint is
advisory. Rerun `veryn analyze` to decide whether the change meets the
requirement.

Choose a predicate in **Check** to show only matching paths. The count
includes each obligation once, even if it has several paths. Hiding an
obligation does not make it pass. Choose **All checks** to clear the filter.

Choose a function in **Entrypoint** to show only the paths that start at
that slice root. Sibling handlers with the same name are told apart by
their disambiguator (`#n`). The Check and Entrypoint filters combine.
Hiding an obligation does not make it pass. Choose **All entrypoints** to
clear this filter.

For each diff entry without an edge in the map, the 3D view shows the
entrypoint (slice root) and labels its source: `head` if present, otherwise
`base`. If that side has no slice root, as with a shared-route sink or an
older diff, the panel says `entrypoint: not recorded`. A malformed slice
makes the diff invalid (exit `65`). The label does not change the verdict.

Every report string the 3D view displays (labels, ids, states, diff marks
and details) is shown on one line: control characters, line and paragraph
separators and bidirectional formatting characters are shown as spaces.
Ids are still matched by their exact bytes.

Line colors distinguish WhyFlow classes. Omit `--before` for a single
report. With `--before`, select **Before** or **After** to switch between
reports without moving the camera. The map opens on **After**.
Without a diff, a thick line marks a `gained` path. A dashed
line marked `lost` means the path disappeared or its evidence weakened.
If an established path becomes `Unknown`, the line uses the `Unknown`
color and the panel shows `lost / Unknown` with the earlier state listed
separately. In **Before**, a gray dashed line marked `lost (before only)`
means the path is absent from the new report.

To add the same attention marks as the PR comment, save the JSON output
of `veryn diff` for the same inputs and pass it to the 3D view:

```sh
veryn diff base-dir head-dir --format json > diff.json
veryn view after.json --before before.json --diff diff.json --3d --out review.html
```

In **After**, a red glow marks paths that need attention. A thick line
with a dot marks a `gained` obligation. All paths with the same
obligation ID share one mark. The panel lists unmatched entries and
extra entries for duplicate IDs. The number of distinct matched IDs
plus the number of unplaced entries equals the total diff entry count.

Marks can be missing if the comparison is incomplete, the reports are
not comparable, or the policy changed. An edge without a red mark is
not necessarily protected. The diff never changes the reported class.
`--diff` requires `--3d` (exit `64`). An unreadable or invalid diff
returns `65` without writing a page.

The file works offline. Its content security policy permits only the
embedded script and style by SHA-256 hash and blocks network requests.
Report text stays in an escaped JSON block. The viewer draws labels on
the canvas and displays details as plain text, never as HTML. The file
contains report data, so share it as carefully as the original reports.
We have not measured the frame rate for large maps.

## Output and errors

Choose a new file in an existing directory. The command never overwrites a
file. It exits with code `64` for invalid arguments or an extension other
than `.svg` or `.html`. It exits with code `2` if it cannot read a report,
validate the layout, or write the output. The SVG view rejects a malformed
`shared` section with exit code `2`.

# View a saved report with WhyFlow

Use `veryn view` to trace an obligation from its entrypoint to its sink.
The viewer reads `veryn.analysis/0` JSON and does not rerun analysis.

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

## 3D view

To explore the paths on a rotating map, write an HTML file with `--3d`:

```sh
veryn view after.json --before before.json --3d --out map.html
```

Entrypoints sit above guards and assumptions. Sinks sit below them. Drag
to rotate, scroll to zoom, and select a node to read its full label and
the recorded states of its paths. With the map in focus, use Left and
Right to select nodes, Up and Down to rotate, and `+` and `-` to zoom.

Line colors distinguish WhyFlow classes. Omit `--before` for a single
report. In a comparison, a thick line marks a `gained` path. A dashed
line marked `lost` means the path disappeared or its evidence weakened.
If an established path becomes `Unknown`, the line uses the `Unknown`
color and the panel shows `lost / Unknown` with the earlier state listed
separately. A gray dashed line marked `lost (before only)` means the path
is absent from the new report. Its earlier state appears only under `Before`.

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
validate the layout, or write the output. A project report
(`veryn.analysis/1`) is not a valid input.

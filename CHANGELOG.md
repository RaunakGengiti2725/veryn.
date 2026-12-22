# Changelog

## 0.1.0 (preview)

This is the first preview of veryn. Read [the limits](docs/limits.md) for known incorrect results and calls the analysis can miss.

### Analysis
- `veryn analyze <dir>` reads a project and its `policy.toml` and reports each sensitive call that the policy names as `EstablishedUnderModel`, `StaticCandidate` or `Unknown` with its causes ([policy](docs/policy.md), [report](docs/report-format.md)).
- TypeScript files (`.ts`) with SQL for PostgreSQL or SQLite get answers. TSX, JavaScript and Python are early, and most ordinary handlers in them are Unknown.
- Calls in 15 other languages are found by name and reported as Unknown ([grammars](docs/grammars.md)).
- Each `EstablishedUnderModel` answer that rests on a guard lists assumptions that it depends on. The limits name more that it does not list.

### Policy
- `veryn init <dir>` writes a policy draft for TypeScript projects. Nothing in the draft counts until you review it and save it as `policy.toml` ([init](docs/init.md)).

### Output
- Reports as a summary, JSON, GCC-style lines ([diagnostics](docs/diagnostics.md)) and SARIF 2.1.0 ([SARIF](docs/sarif.md)).
- `veryn receipts`, `veryn explain` and `veryn view` read a saved report and show the evidence for a result ([receipts](docs/receipts.md), [viewer](docs/whyflow.md)).
- `veryn witness` prints the recorded evidence of one obligation in detail, as text or JSON ([receipts](docs/receipts.md#inspect-witness-detail)).
- `veryn statusline` prints one line about a saved report ([status line](docs/statusline.md)), and `--stats-out` writes counts ([statistics](docs/stats.md)).

### Comparing two versions
- `veryn diff <base> <head>` compares two directories. It compares two separate analyses and does not reason about the change itself ([diff](docs/diff.md)).
- `veryn comment` turns a saved comparison into text for a pull request ([comment](docs/comment.md)), and `veryn review --for-agent` into a brief for a coding agent ([review](docs/review.md)).
- `veryn shadow` compares the places of findings with the comments of a review bot ([shadow](docs/shadow.md)).

### Other commands
- `veryn links <dir>` matches HTTP calls with route registrations. It has no effect on the answers of `veryn analyze` ([links](docs/links.md)).
- `veryn hooks init` sets up advisory context for Claude Code, Cursor or Codex. The hooks do not approve or block an edit, and they were tested only with simulated events ([hooks](docs/hooks.md)).

### Not in this release
- Binaries are unsigned. There are archives for Linux with glibc and for macOS, each for x86_64 and ARM64, and none for Windows or musl.
- There is no npm package.
- There is no Git integration. Check out each version into its own directory for `veryn diff`.

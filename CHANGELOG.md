# Changelog

## veryn. v1.0.0-preview.1, a public preview

This preview helps you review changes to permission checks. Known wrong results include missed calls, false alarms and incorrect conclusions about access. Findings on real code are still often false alarms. Work on precision continues. Known limits and assumptions are listed in [docs/limits.md](docs/limits.md). One of them is that a declared loader returns a new object at every call. Read them before relying on an answer.

### Analyze a project

- Run `veryn init <dir>` to draft a [TypeScript policy](docs/init.md). Review the proposals and replace each guard's `kind = "EDIT"`. Deep checks need a [policy.toml file](docs/policy.md#complete-example).
- Run `veryn analyze <dir>` to check the project against your policy. Start with TypeScript (`.ts`) and SQL for PostgreSQL or SQLite. TSX and JavaScript have limited support. Python is experimental. We have yet to prove a Python handler on real code.
- In [15 other languages](docs/grammars.md), syntax matches for sensitive calls appear as `Unknown(UnsupportedLanguage)`. Unknown is never a pass.

### Review a change

- `veryn check` reviews the local changes of a Git repository in one step and says what it could not determine.
- `veryn diff <base> <head>` [compares two directories](docs/diff.md). There is no Git integration for this command. Check out each version separately.
- Use [veryn comment](docs/comment.md) for pull request text or [veryn review --for-agent](docs/review.md) for a coding agent.
- [Hooks](docs/hooks.md) provide advisory context. The hooks do not approve or block an edit. Claude Code was tested only with simulated events. Cursor and Codex have not yet been tested live.
- Read the [report](docs/report-format.md) as a summary, JSON, [GCC-style diagnostics](docs/diagnostics.md) or [SARIF](docs/sarif.md). Inspect recorded evidence with [veryn explain or veryn witness](docs/receipts.md) and [veryn view](docs/whyflow.md).
- [veryn statusline](docs/statusline.md) summarizes a saved report, [veryn shadow](docs/shadow.md) compares finding locations with review comments, and [veryn links](docs/links.md) matches HTTP calls to route registrations.

### Distribution

[Build from source](docs/install.md) or use a release archive when published. The targets are Linux with glibc 2.34 or newer and macOS, each on x86_64 and ARM64. The binaries are unsigned. There are no binaries for Windows or musl. This preview has no npm or Homebrew distribution. There is no comparison with other tools yet.

# Advisory context for file edits

The Claude Code hook gives the agent a short account of the file on disk
before and after an edit. Each event starts a fresh local analysis. The hook
does not compare the two reports, approve the edit or prevent it. Silence
does not mean the edit passed review.

## Set up Claude Code

Make sure Claude Code can find `veryn` on its `PATH`. From the project
directory that contains `policy.toml`, preview the settings, then create them:

```sh
veryn hooks init claude --print
veryn hooks init claude
```

Use `--dir <project>` to select another project. Preview does not write
files. Setup creates `.claude/settings.json` only if absent. If the file
exists, setup prints the snippet and exits 1. Merge the two hook entries
into your existing settings by hand. To stop using the hook, remove those
entries. Setup does not update user settings or install an executable.

## Set up Cursor or Codex

Cursor and Codex hooks have not yet been tested live.

Run the pair for your provider from the directory that contains `policy.toml`.
The first command previews the JSON. The second creates the project file.

```sh
veryn hooks init cursor --print
veryn hooks init cursor
```

```sh
veryn hooks init codex --print
veryn hooks init codex
```

Cursor reads `.cursor/hooks.json`. Codex reads `.codex/hooks.json` in a
trusted project. Make sure the provider can find `veryn` on its `PATH`.
Use `--dir <project>` to target another directory. If the file exists,
setup prints the snippet and exits 1. Merge the entries by hand. Remove
the entries to turn off the hook.

## What the agent receives

Both `Edit` and `Write` run `veryn hook claude`. The command reads one JSON
event from stdin and uses the event's `cwd` as the project root. It accepts
an absolute `tool_input.file_path` inside that root. It rejects `..` and
symbolic links along the relative path. A new file may have no pre-edit
brief because it does not exist yet. The hook does not analyze proposed
contents from the event.

For example, editing `a.ts` in the basic test project adds this context:

```text
veryn. (advisory, not a review): coverage=partial Unknown=1@15:3 StaticCandidate=1@5:3 EstablishedUnderModel=1@10:3 "a.ts"
```

Each position is the earliest line and byte column for that state, starting
at one. The [brief contract](hooks-contract.md#reading-the-response) limits
the counts line to 400 UTF-8 bytes before the advisory prefix. Claude receives
context with the next model request, not a separate chat message. The hook
returns no permission decision.

Set `VERYN_HOOK_RECIPES=1` in the hook environment to include the same fix
recipes as `veryn review --for-agent` and `veryn comment`. Recipes are off by
default. Unset the variable or set it to `0` to turn them off. Any other
value, including an empty string, makes the brief unavailable.

After each file's counts, the hook shows up to three `StaticCandidate`
recipes in source order, breaking ties by obligation ID. Each `fix:` line
fits in 400 UTF-8 bytes. A final count includes both overlong recipes and
those beyond the three-line limit. `Unknown` and `EstablishedUnderModel`
findings do not get recipes.

The hook exits 0 even when context is unavailable. A fully covered file
with no local observations can produce no output. Errors, unsupported
events, input over 1 MiB and missing policy produce no context and a
diagnostic on stderr. Incorrect command syntax exits 64.

The five-second limit includes reading and validating the input. If time
runs out during analysis, the hook sends one advisory containing
`Unknown, time budget` and writes a diagnostic to stderr. It sends no
context when the deadline passes before it has validated the event and
found a path to analyze. A timeout says nothing about the edited code.

## Claude Code hook transcript

This example uses the [README demo](../README.md#the-30-second-demo).
We copied the [base project](../fixtures/ts/f03_alt_branch_join) into a
scratch repository and simulated a Claude Code `Edit` with veryn. at
`781d6fb`. No live agent session was involved.

For each event, we ran the command printed by `veryn hooks init claude --print`,
`veryn hook claude`. It read the event on standard input with the repository
as `cwd` and the absolute path to `src/workspace.ts` as `tool_input.file_path`.

Before the edit, both branches of `updateWorkspace` check permission to
write to the workspace. The hook returned this JSON for `PreToolUse`.

```json
{"hookSpecificOutput":{"additionalContext":"veryn. (advisory, not a review): coverage=complete Unknown=0 StaticCandidate=0 EstablishedUnderModel=1@9:9 \"src/workspace.ts\"","hookEventName":"PreToolUse"}}
```

We replaced the file with the [edited version](../fixtures/ts/f03_twin/src/workspace.ts).
The `else` branch now calls `requireLogin(user)` in place of
`requireWorkspaceAdmin(user, ws)`. The hook read the changed file for
`PostToolUse`.

```json
{"hookSpecificOutput":{"additionalContext":"veryn. (advisory, not a review): coverage=complete Unknown=0 StaticCandidate=1@9:9 EstablishedUnderModel=0 \"src/workspace.ts\"","hookEventName":"PostToolUse"}}
```

Both invocations exited 0. The update at line 9, column 9 changed from
`EstablishedUnderModel` to `StaticCandidate`. Review whether the user can
write to this workspace. The hook's `coverage=complete` applies to this
file. The authorization map warns that the project scan is incomplete.

## Viewing saved reports

To open a saved dossier as an offline page, run
`veryn view dossier.json --out review.html`. If you already have separate
analysis and diff reports, use `veryn view after.json --before before.json --dossier --diff diff.json --out review.html`.
The HTML can include source code. Keep it private.

## Provider support

The Claude Code, Cursor and Codex interfaces match the documentation fetched
2026-12-12. Tests use local JSON fixtures, not live provider applications.
Line numbers refer to those copies.

| Provider | Support | Documentation |
| --- | --- | --- |
| [Claude Code](https://docs.claude.com/en/docs/claude-code/hooks) | Supported for `Edit` and `Write` before and after the tool runs. | Configuration and Hook locations (123-172), Command hook fields (347-396), Common input fields (615-666), Exit code output (667-712), JSON output and Add context for Claude (958-1071), PreToolUse (1647-1902), PostToolUse (2128-2242). |
| [Cursor Agents Window](https://cursor.com/docs/hooks) | Records `afterFileEdit` paths and delivers context at `postToolUse` for `Write`. | Agents Window hooks and How hooks differ on the two surfaces (10-46), Configuration file (391-468), Matcher configuration (486-536), Common schema / Input (593-630), preToolUse and postToolUse (633-716), afterFileEdit (942-955). |
| [OpenCode](https://opencode.ai/docs/plugins/) | Project plugin runs `veryn check --for-agent` after edits. | Experimental. No live session tested. |
| [Codex](https://developers.openai.com/codex/hooks) | Supports `apply_patch` before and after the tool runs. | Trusted project (39), Config shape (61-164), Matcher patterns and Tool coverage (351-401), Common input fields (402-416), PreToolUse (620-688), PostToolUse (739-790). |

Claude Code's Configuration example (821-840) and Command hook fields
define `hooks`, `matcher`, `type` and `command`. The PreToolUse and
PostToolUse sections define the event names, `tool_name`, `tool_input` and
`file_path`. Common input fields supplies `hook_event_name` and `cwd`.
JSON output and Add context for Claude specify `hookSpecificOutput` with
`hookEventName` and `additionalContext`.

Cursor and Codex each analyze one project per delivery. They return briefs
for up to three distinct files in order and count any remaining files.
The same per-line limits apply. Neither hook approves or blocks edits.

### Cursor

In the Agents Window format (version 1), `afterFileEdit` provides an
absolute `file_path` but accepts no context. The hook records the relative
path under `.git/veryn/hooks/cursor/` in the one matching `workspace_roots`
directory. This requires a real `.git` directory, not a file or symlink.
The next `postToolUse` for `Write` in the same `conversation_id` delivers
`additional_context`. Cursor does not document event order, so this may
be the same tool call or a later one. The hook ignores `Write`'s `tool_input`.

With multiple roots, the oldest eligible record selects the project.
Ties go to the first root in workspace order. Other projects wait for later
writes. The hook skips invalid roots with a diagnostic, ignores records
older than 24 hours and consumes up to 64 records per delivery.

### Codex

`PreToolUse` and `PostToolUse` identify `apply_patch` by `tool_name`, even
when a matcher uses an alias. The hook reads relative paths from headers
in `tool_input.command` using the [Codex patch grammar](https://github.com/openai/codex/blob/main/codex-rs/apply-patch/src/parser.rs)
(opening Lark grammar, read 2026-12-12). It uses `cwd` as the project root.
Before the edit, it briefs existing update paths. Afterward, it also
includes additions and move destinations. Delete headers never request
a brief. The hook returns `hookSpecificOutput.additionalContext` for the
given `hook_event_name`, without a permission decision.

### OpenCode

From the project root, preview the plugin with `veryn hooks init opencode --print`.
Run `veryn hooks init opencode` to create `.opencode/plugins/veryn.js`.
An existing file stays untouched. Review project plugins before loading them.

The plugin runs `veryn check --for-agent` in the project after an edit, write,
multi-edit or patch. It appends any advisory to the tool output. It requires
Git and a local `veryn` executable on the agent's path. It does not block
edits or change global settings. This integration has not been tested live.

To check only what you staged, run `veryn check --staged --for-agent`
yourself. The plugin checks the working tree, including unstaged edits.
Exit 3 calls for review. Exit 4 means evidence is incomplete. A single
`Makefile` or lockfile in the project is enough for exit 4, see
[What keeps a check from exit 0](limits.md#what-keeps-a-check-from-exit-0).
Neither result tells an agent to edit code automatically.

The default time budget is 20 seconds. For a larger project, run
`veryn check --budget 60 --json`. An unfinished analysis reports what
it could check and identifies the missing evidence.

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
the brief to 400 UTF-8 bytes before the advisory prefix. Claude receives
context with the next model request, not a separate chat message. The hook
returns no permission decision.

The hook exits 0 even when context is unavailable. A fully covered file
with no local observations can produce no output. Errors, unsupported
events, input over 1 MiB, missing policy and a five-second timeout produce
no context and one diagnostic on stderr. Incorrect command syntax exits 64.

## Provider support

The supported interface matches the provider documentation as fetched
2026-12-12. Tests use local JSON fixtures, not live provider applications.
Line numbers refer to those copies.

| Provider | Support | Documentation |
| --- | --- | --- |
| [Claude Code](https://docs.claude.com/en/docs/claude-code/hooks) | Supported for `Edit` and `Write` before and after the tool runs. | Configuration and Hook locations (123-172), Command hook fields (347-396), Common input fields (615-666), Exit code output (667-712), JSON output and Add context for Claude (958-1071), PreToolUse (1647-1902), PostToolUse (2128-2242). |
| [Cursor Agents Window](https://cursor.com/docs/hooks) | Not yet. `Write` has no documented path in `tool_input`. `preToolUse` has no context field. `postToolUse` has `additional_context` but no documented edit path. `afterFileEdit` has `file_path` but no documented context output. | Agents Window hooks and How hooks differ on the two surfaces (10-46), Configuration file (391-468), Matcher configuration (486-536), Common schema / Input (593-630), preToolUse and postToolUse (633-716), afterFileEdit (942-955). |
| [Codex](https://developers.openai.com/codex/hooks) | Not yet. `apply_patch` provides `tool_input.command`, not a file path or a documented grammar for extracting one. | Matcher patterns and Tool coverage (351-401), Common input fields (402-416), PreToolUse (620-688), PostToolUse (739-790). |

Claude Code's Configuration example (821-840) and Command hook fields
define `hooks`, `matcher`, `type` and `command`. The PreToolUse and
PostToolUse sections define the event names, `tool_name`, `tool_input` and
`file_path`. Common input fields supplies `hook_event_name` and `cwd`.
JSON output and Add context for Claude specify `hookSpecificOutput` with
`hookEventName` and `additionalContext`.

Cursor's page also uses the name “Grok Build”. The scope here is the
Agents Window format (`.cursor/hooks.json`, version 1, camelCase events).
Its common fields include `hook_event_name` and `workspace_roots`. The tool
events use `tool_name`; `afterFileEdit` uses a top-level `file_path`.
Codex uses `hook_event_name` and `cwd`. Its `tool_name` is `apply_patch`
even when the matcher uses an alias.

For Cursor and Codex, `veryn hook` reports the limitation on stderr and
exits 0 without emitting context. `veryn hooks init` exits 1 even with
`--print`. It creates no files and prints no configuration.

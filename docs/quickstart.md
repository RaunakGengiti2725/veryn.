# Walkthrough: from install to the agent loop

This page walks one project folder through installing `veryn`, writing a starter policy, running a first analysis, comparing two runs, and previewing agent hook configuration. A test checks that each `veryn` command on this page starts with a form that the CLI's own usage text lists, and that the install lines match the README.

## 1. Install

Build and install `veryn` from source with the pinned toolchain from the checkout root:

```sh
cargo +1.100.1 fetch --locked
cargo +1.100.1 build --offline --locked -p veryn-cli --bin veryn
cargo +1.100.1 install --locked --path crates/veryn-cli
```

Check the installed version with `veryn --version`. Run `veryn --help` to see the commands before you start.

See [install.md](install.md) for offline and minimum-toolchain details.

## 2. Write a starter policy

Generate a draft policy for your project directory:

```sh
veryn init <dir>
```

Every proposal in `policy.draft.toml` is `UNCONFIRMED`. init chooses the proposals from call names. It never chooses the `kind` of a guard: every guard says `kind = "EDIT"` with the facts init saw in its definition, and `veryn analyze` refuses a `policy.toml` in which an uncommented guard still says `kind = "EDIT"`; replace each one with `throws`, `async_throws`, `returns_bool`, `async_returns_bool` or `returns_checked`. In this version a `returns_checked` guard gives no proof; see [limits.md](limits.md). Review the draft carefully and save the reviewed result as `policy.toml`. `veryn analyze` reads only `policy.toml` and never reads `policy.draft.toml`. See [init.md](init.md) for details on the draft format and review steps.

## 3. Analyze

Run a cold analysis with summary output:

```sh
veryn analyze <dir> --format summary
```

The first line of stdout is `veryn. summary v0`. In other cases, for example a project without a `policy.toml` or with files in other languages, it is `veryn. project summary v1`. Each obligation line starts with its verdict class, defined in [report-format.md](report-format.md). `Unknown` is never a pass.

## 4. Compare two runs

Compare two analyzed copies of a project:

```sh
veryn diff <base> <head>
```

The first line of stdout is `veryn. diff v0: comparison of two cold analyses, not a relational proof`. For a completed comparison, exit status `0` is returned only when both sides are comparable and complete, under the same policy, with nothing needing attention; otherwise the exit status is `3`. A usage error or a failed output write gives another status. An incomplete side alone gives exit `3`, even for two identical copies. See [diff.md](diff.md) for the full exit status table and summary fields.

## 5. Connect an agent

Preview the hook configuration for your editor or agent runner:

```sh
veryn hooks init <claude|cursor|codex> --dir <project> --print
```

With `--print`, the command prints the hook configuration without writing anything. Without `--print`, it creates `.claude/settings.json` for `claude`, `.cursor/hooks.json` for `cursor`, or `.codex/hooks.json` for `codex` only if the file is absent; if the file already exists, setup prints the snippet and exits `1` so you can merge the entries by hand, without modifying user settings. See [hooks.md](hooks.md) for the hook behavior and provider details. The hook commands are tested with simulated events, not with live agent sessions. The tests cover the text a hook prints for synthetic events and the files that setup creates or refuses to replace; they cannot show how a live agent uses them.

## What this walkthrough does not show

- No published prebuilt binaries yet; installation builds from source.
- `veryn init` proposes entries only for TypeScript.
- Hooks are tested only with simulated events and file checks, not with live agent sessions.
- No timing is claimed for any step.

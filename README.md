# veryn.

**Public preview.** veryn. looks for edits, for example from a coding agent, that drop a permission check, and it lists what it could not decide. It reads source code on your computer and calls no language model.

1. **Install** into one Git project, on macOS or on Linux with glibc 2.34 or newer, from the release on. In Claude Code, run `/plugin marketplace add RaunakGengiti2725/veryn.` and then `/plugin install veryn`, and choose project scope. In any other terminal, run `curl -fsSL https://github.com/RaunakGengiti2725/veryn./releases/download/v1.0.0-preview.1/install.sh | sh` in your project. Then run the last line that it prints, so that this terminal finds `veryn`.
2. **Run** `veryn` in your project after an edit. The Claude Code plugin runs the same check after each edit by itself, but draws no map. It does not change your `PATH`, so to run veryn. yourself after a plugin install, type `.git/veryn/bin/veryn` at the project root.
3. **Read** the answer. After a run, `veryn open` shows the map and `veryn why` gives the reasons. After a plugin install, use the same path for these two.

![Terminal output of veryn. One file changed since the last commit, and no file was found that depends on it. A permission check no longer holds in src/workspace.ts at line 9. Not everything could be checked.](docs/receipt.svg)

Real output of `veryn`, exit code 3, for the edit in the [example below](#the-30-second-demo), which has a policy. Permission checks need a `policy.toml` file that you write. **Unknown is never a pass.** Known limits and assumptions are listed in [docs/limits.md](docs/limits.md). Read them before relying on a report.

## What you are looking at

![One handler, updateWorkspace, has two recorded guard sites and one Established operation. A warning says the scan is incomplete.](crates/veryn-render/authorization-map.png)

`veryn view` draws this map from a saved report. Green means that the check was established under your policy. The notice says that the scan was incomplete.

## Use veryn. with a coding agent

With veryn. installed, `veryn setup` looks for Claude Code, Cursor, Codex and OpenCode in this project and sets up project hooks for them. It does not overwrite existing settings. For Claude Code, use either the plugin or these hooks, not both, or each edit is checked twice. The hooks work only if your editor finds `veryn` on its `PATH`; the Claude Code plugin does not need that. `veryn --agent` prints a short brief for an agent. `veryn help all` lists every command.

For a source install, you need [rustup](https://rustup.rs/), Rust 1.100.1 and a native C/C++ toolchain. Clone the repository and enter the checkout.

```console
$ git clone https://github.com/RaunakGengiti2725/veryn.
$ cd "veryn."
```

1. **Install** from the checkout with `cargo +1.100.1 install --locked --path crates/veryn-cli`. Make sure Cargo’s bin directory is on your `PATH`.
2. **Get feedback on edits.** In the project that contains your policy, run `veryn hooks init claude`. It creates project hooks for Claude Code. If settings already exist, [merge the printed entries](docs/hooks.md#set-up-claude-code).
3. **Review a change.** Run `veryn review --for-agent diff.json` to turn a saved comparison into a [review brief](docs/review.md). Create the input with `veryn diff base head --format json > diff.json`, where `base` and `head` are two project directories. Exit code 3 still produces a report. In a Git repository, `veryn check --for-agent` compares your edits with `HEAD` in one step. If there are none, it compares with the default branch: the first that exists of `origin/HEAD`, `origin/main`, `origin/master`, `main` and `master`. It exits with 0 only if nothing needs attention and nothing was left undecided, so another exit code is normal on real projects.

[SKILL.md](SKILL.md) tells a coding agent when to run veryn. and how to read the answer.

## What it catches, and what it does not catch yet

**It catches**, in TypeScript handlers it can read and under a policy you write:

- **A weaker check.** A login check stands where the policy asks for permission on the row ([example](fixtures/ts/f01_login_vs_admin/src/workspace.ts)).
- **A check missing on one path.** One branch checks permission and the other does not ([example](fixtures/ts/f03_twin/src/workspace.ts)).
- **A check on the wrong row.** The code checks one workspace and updates another ([example](fixtures/ts/fwr_wrong_row/src/workspace.ts)), or loads a new one after the check ([example](fixtures/ts/f02_reassign_invalidates/src/workspace.ts)).

Separately, `veryn links <dir>` lists HTTP calls for which it found no matching route. It needs no policy. See [what it recognizes](docs/links.md).

**It does not catch yet:**

- **Anything without a policy.** You name the guards, the tables and the calls that matter. Without that, you get an inventory and no checks.
- **Most ordinary handlers.** In this preview a check is established only in simple forms, such as a handler that gets the user as its own parameter. Expect Unknown for most others.
- **Another guard after the check.** If a second guard runs between the check of a loaded row and the write, as in `admin(user, row)`, `login(user)`, `save(row)`, the answer is Unknown. Put the check of the row last, directly before the write.
- **A loaded row with an awaited check.** In TSX, JavaScript and Python, the answer is Unknown if the handler loads a row and then awaits the check, as in `await admin(user, row)`. A guard that needs no `await` avoids this.
- **Its own mistakes.** On real code, findings are still often false alarms. veryn. can also report a check as established when it does not hold.
- **Calls it does not recognize.** Such a call can be missing from the report. An empty list does not mean that every call was checked.
- **Checks outside the handler.** A handler that relies on middleware or on rules in the database can get a false alarm.
- **Most code that is not TypeScript.** TSX and JavaScript support is limited and Python is experimental. In 15 other languages, matched calls are listed as Unknown.
- **Deploy order.** It does not check whether old and new versions of your services work together during a rollout.

## Why parsed, and not drawn by a model

The connections in the report come from parsed source code. No model draws them, so the same input gives the same picture. Import connections are read for TypeScript, JavaScript, Python, Rust and Go. Most imports that veryn. cannot settle are counted as unknown and get no line. Some forms are not counted at all; see [the limits](docs/limits.md). A missing line therefore does not mean that nothing depends on a file. The page contains excerpts of your source code, so look at it before you share it.

## The 30-second demo

An AI-style edit swaps a permission check. In the base, the `else` branch of `updateWorkspace` calls `requireWorkspaceAdmin(user, ws)` before writing to the database. In the head, the same branch calls `requireLogin(user)` instead. The edited function still looks guarded.

The [map above](#what-you-are-looking-at) shows the base project analyzed with veryn. at `781d6fb`. To make your own, run `veryn analyze <dir> --coverage --format json > report.json`, then `veryn view report.json --out map.html`.

<!-- veryn:demo:source:begin -->
```diff
--- a/fixtures/ts/f03_alt_branch_join/src/workspace.ts
+++ b/fixtures/ts/f03_twin/src/workspace.ts
@@ -1,10 +1,10 @@
 // src/workspace.ts
-import { requireServiceWrite, requireWorkspaceAdmin } from "./auth";
+import { requireServiceWrite, requireWorkspaceAdmin, requireLogin } from "./auth";
 import { db } from "./db";

 export async function updateWorkspace(user, wsId, name, viaService) {
   const ws = await db.loadWorkspace(wsId);
   if (viaService) { await requireServiceWrite(user, ws); }
-  else            { await requireWorkspaceAdmin(user, ws); }
+  else            { await requireLogin(user); }
   await db.query("UPDATE workspaces SET name = $1 WHERE id = $2", [name, ws.id]);
 }
```
<!-- veryn:demo:source:end -->

After [installing veryn.](#use-veryn-with-a-coding-agent), compare the two directories from the checkout root.

```sh
veryn diff fixtures/ts/f03_alt_branch_join fixtures/ts/f03_twin
```

<!-- veryn:demo:diff:begin -->
```text
veryn. diff v0: comparison of two cold analyses, not a relational proof
comparable=true complete=false policy_changed=false
incomplete base: enumeration_incomplete,file_causes,file_enumeration_incomplete,files_not_indexed,lower_bound
incomplete head: enumeration_incomplete,file_causes,file_enumeration_incomplete,files_not_indexed,lower_bound
language="typescript" counted, not compared: base: files=3 unanalyzed_sink_sites=0 syntax_sinks=0 enumeration_complete=false; head: files=3 unanalyzed_sink_sites=0 syntax_sinks=0 enumeration_complete=false
removed=0 added=0 lost=1 gained=0 new_unknown=0 changed=0 unchanged=0
lost src/workspace.ts:9:9 query EstablishedUnderModel -> StaticCandidate missing: no derivation for ws#0.id@0
needs attention: attention_items=1 complete=false comparable=true policy_changed=false
```

Exit status: `3`
<!-- veryn:demo:diff:end -->

## What it just did

veryn. analyzed each directory on its own, from scratch, under the `policy.toml` in that directory. The policy names the entry point (`updateWorkspace`), the guards (`requireServiceWrite`, `requireWorkspaceAdmin`, `requireLogin`) and what each one establishes, and the sensitive call (`db.query` with an `UPDATE` on `workspaces`). Here both policies are identical. For the sensitive call, the policy requires `Allowed(user, update, workspace)` on every path that reaches it.

The policy also says that the first parameter, `user`, is the signed-in user. veryn. does not check that callers pass the right one.

The `lost` line is the finding. At `src/workspace.ts:9:9`, the `db.query` call, the requirement went from `EstablishedUnderModel` in the base to `StaticCandidate` in the head:

- `EstablishedUnderModel` means that, within the model veryn. uses (the policy, plus the TypeScript subset it understands), every path from the entry point to the call establishes the requirement. In the base, both branches do: `requireServiceWrite` and `requireWorkspaceAdmin` each imply `Allowed(user, update, workspace)`.
- `StaticCandidate` means veryn. found a path, within its model, on which no step establishes the requirement. In the head, the `else` branch runs `requireLogin(user)`, which only establishes that the user is logged in. The text after `missing:` names what no step on that path derives: permission over the workspace row (`ws#0.id`). A `StaticCandidate` is a candidate for review, not a confirmed defect: the model may be missing a fact that the real program has, and veryn. did not run the code.
- `Unknown`, which does not appear here, means veryn. could not decide, for example because a call was dynamic or a language has no deep analysis. Unknown is never a pass.

This is a comparison of two cold analyses, not a relational proof. veryn. did not prove anything about how the head behaves relative to the base; it compared what each separate analysis could establish.

Both sides also say `complete=false`. The deep TypeScript analysis and the syntax inventory do not record the same definitions for the two methods of `db` in `src/db.ts` (cause `DefinitionSpanGap`), so the report marks the inventory incomplete and treats its counts as lower bounds. veryn. says so instead of hiding it. Exit status `3` means something needs attention: here both the lost protection and the incomplete sides. Exit `0` happens only when both sides are comparable and complete, the policy is unchanged, and nothing needs attention. [docs/demo.md](docs/demo.md) walks through every line of the output, and [docs/diff.md](docs/diff.md) defines every class and reason.

## Quick start

Build from source with the pinned toolchain, from the checkout root. The fetch needs network access once; the build and install then work offline.

```sh
cargo +1.100.1 fetch --locked
cargo +1.100.1 build --offline --locked -p veryn-cli --bin veryn
cargo +1.100.1 install --locked --path crates/veryn-cli
```

The `build` command builds `veryn` into `target/debug` (or `$CARGO_TARGET_DIR/debug`). The `install` command installs it into Cargo's bin directory so that `veryn` is on your `PATH`. [docs/install.md](docs/install.md) has offline and minimum-toolchain details.

Inventory and analyze one project folder:

```sh
veryn analyze <dir>
```

Write a starter policy draft for a TypeScript project:

```sh
veryn init <dir>
```

`veryn init` writes `<dir>/policy.draft.toml`. Every proposal in it is UNCONFIRMED, guessed from the names of called functions, and commented out. `veryn analyze` never reads the draft. Each proposed guard starts with `kind = "EDIT"`. Replace that placeholder before enabling the guard or `veryn analyze` will reject the policy. Review the [draft](docs/init.md), then save the rules you accept in [`policy.toml`](docs/policy.md).

Compare two copies of a project, for example a checkout before an edit and a checkout after it:

```sh
veryn diff <base> <head>
```

Prebuilt binaries, when published, are on the [releases page](https://github.com/RaunakGengiti2725/veryn./releases).

## Honest limits

- Deep analysis covers TypeScript, JavaScript, TSX and Python, each only for a project with policy.toml. On JavaScript and TSX, a guard defined in a JavaScript or TSX file of the analyzed project does not bind yet; on Python, a relatively imported guard is not modeled; on all three, a row from a declared loader is not linked to the key that it was loaded with, so a check of the row does not cover a write by that key. Those obligations stay Unknown. In all four languages, a check before a loop does not cover a write inside the loop, so that write is Unknown too.
- Without a policy, veryn. reports an inventory and says `no policy`; zero matches then tell you nothing.
- veryn. parses 19 pinned grammars. The other 15 pinned grammars are syntax-only, and so are the four deep-analysis languages outside that analysis: each sensitive call the policy matches there is reported as `Unknown(UnsupportedLanguage)`. Syntax matches use names and do not resolve scope, and a nearby guard is a hint, not evidence. A file with no grammar stays visible and makes the inventory incomplete.
- Only `veryn check` reads Git revisions. `veryn diff` compares two directories.
- Agent hook adapters ([docs/hooks.md](docs/hooks.md)) give advisory context only and do not approve or block edits. The [Claude Code example](docs/hooks.md#claude-code-hook-transcript) uses local events. Cursor and Codex hooks have not yet been tested live.
- Unknown is never a pass. A skipped, unsupported or incomplete check is reported as such.
- A handler that loads a row and then checks `request.user` is `Unknown`, also when it is correct, because other code can change the request while the handler waits. [docs/limits.md](docs/limits.md) shows the forms that are established.
- veryn. never calls code safe, secure, verified or proven; it reports what one analysis, under one policy and one model, could establish.
- [docs/limits.md](docs/limits.md) lists every Unknown cause, when it appears and what you can change.

Reports come as a summary (default), JSON (`--format json`, with `--pretty`) and GCC-style diagnostics (`--format gcc`) with one-based lines and UTF-8 byte columns. `veryn analyze` exits `0` when it wrote a report, even when checks are unknown, `1` on invalid input or a runtime error, and `64` on incorrect usage. [docs/diagnostics.md](docs/diagnostics.md) describes the formats.

## Feature matrix

These small synthetic scenarios show which examples pass. They do not measure how often veryn. can establish a check in ordinary code.

<!-- veryn:matrix:begin -->
Generated from fixtures/conformance/matrix.tsv. Do not edit by hand.

| Lane | Status | Passed | Failed | Unsupported | Not run |
| --- | --- | ---: | ---: | ---: | ---: |
| tree-sitter/bash | coverage only | 0 | 0 | 0 | 20 |
| tree-sitter/c | coverage only | 0 | 20 | 0 | 0 |
| tree-sitter/cpp | coverage only | 0 | 20 | 0 | 0 |
| tree-sitter/csharp | coverage only | 0 | 20 | 0 | 0 |
| tree-sitter/dart | coverage only | 0 | 20 | 0 | 0 |
| tree-sitter/elixir | coverage only | 0 | 0 | 0 | 20 |
| tree-sitter/go | coverage only | 0 | 20 | 0 | 0 |
| tree-sitter/java | coverage only | 0 | 20 | 0 | 0 |
| tree-sitter/javascript | all but stable_loop and loop_rebound | 18 | 2 | 0 | 0 |
| tree-sitter/kotlin | coverage only | 0 | 20 | 0 | 0 |
| tree-sitter/lua | coverage only | 0 | 20 | 0 | 0 |
| tree-sitter/php | coverage only | 0 | 20 | 0 | 0 |
| tree-sitter/python | all but stable_loop and loop_rebound | 18 | 2 | 0 | 0 |
| tree-sitter/ruby | coverage only | 0 | 18 | 2 | 0 |
| tree-sitter/rust | coverage only | 0 | 20 | 0 | 0 |
| tree-sitter/scala | coverage only | 0 | 20 | 0 | 0 |
| tree-sitter/swift | coverage only | 0 | 0 | 0 | 20 |
| tree-sitter/tsx | all but stable_loop and loop_rebound | 18 | 2 | 0 | 0 |
| tree-sitter/typescript | all but stable_loop and loop_rebound | 18 | 2 | 0 | 0 |
| oxc/typescript | all but stable_loop and loop_rebound | 18 | 2 | 0 | 0 |

all passed: every conformance scenario passed for this route in the test harness. all but stable_loop and loop_rebound: every other scenario passed, but one check before a loop does not establish a write in every round of it (stable_loop is Unknown), and its wrong twin loop_rebound counts only together with it. coverage only: at least one other scenario did not pass.

The matrix tests the shared analysis in the test harness, with a test policy. It is no statement about `veryn analyze`, which can answer Unknown for the same file. For TSX, JavaScript and Python the command line needs guards and sinks with `lang` and `module`. With such a policy it gives the expected answer for 19 of 20 in typescript, 10 of 20 in tsx, 10 of 20 in javascript, 9 of 20 in python. It establishes none of the wrong examples, but in TSX, JavaScript and Python it reports seven of them as Unknown and not as a finding. For Java it checks no permission. See [each scenario that differs](fixtures/conformance/README.md#command-line).

| Scenario | tree-sitter/bash | tree-sitter/c | tree-sitter/cpp | tree-sitter/csharp | tree-sitter/dart | tree-sitter/elixir | tree-sitter/go | tree-sitter/java | tree-sitter/javascript | tree-sitter/kotlin | tree-sitter/lua | tree-sitter/php | tree-sitter/python | tree-sitter/ruby | tree-sitter/rust | tree-sitter/scala | tree-sitter/swift | tree-sitter/tsx | tree-sitter/typescript | oxc/typescript |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| alias | - | F | F | F | F | - | F | F | P | F | F | F | P | F | F | F | - | P | P | P |
| both_arms | - | F | F | F | F | - | F | F | P | F | F | F | P | F | F | F | - | P | P | P |
| distinct_join | - | F | F | F | F | - | F | F | P | F | F | F | P | F | F | F | - | P | P | P |
| dynamic_call | - | F | F | F | F | - | F | F | P | F | F | F | P | F | F | F | - | P | P | P |
| failure_exits | - | F | F | F | F | - | F | F | P | F | F | F | P | F | F | F | - | P | P | P |
| failure_swallowed | - | F | F | F | F | - | F | F | P | F | F | F | P | F | F | F | - | P | P | P |
| imported_check | - | F | F | F | F | - | F | F | P | F | F | F | P | F | F | F | - | P | P | P |
| loader_equal | - | F | F | F | F | - | F | F | P | F | F | F | P | F | F | F | - | P | P | P |
| loader_other | - | F | F | F | F | - | F | F | P | F | F | F | P | F | F | F | - | P | P | P |
| loop_rebound | - | F | F | F | F | - | F | F | F | F | F | F | F | U | F | F | - | F | F | F |
| one_arm | - | F | F | F | F | - | F | F | P | F | F | F | P | F | F | F | - | P | P | P |
| rebound | - | F | F | F | F | - | F | F | P | F | F | F | P | F | F | F | - | P | P | P |
| shadowed_check | - | F | F | F | F | - | F | F | P | F | F | F | P | F | F | F | - | P | P | P |
| sql_key | - | F | F | F | F | - | F | F | P | F | F | F | P | F | F | F | - | P | P | P |
| sql_nonliteral | - | F | F | F | F | - | F | F | P | F | F | F | P | F | F | F | - | P | P | P |
| sql_wrong_key | - | F | F | F | F | - | F | F | P | F | F | F | P | F | F | F | - | P | P | P |
| stable_loop | - | F | F | F | F | - | F | F | F | F | F | F | F | U | F | F | - | F | F | F |
| straight | - | F | F | F | F | - | F | F | P | F | F | F | P | F | F | F | - | P | P | P |
| wrong_principal | - | F | F | F | F | - | F | F | P | F | F | F | P | F | F | F | - | P | P | P |
| wrong_resource | - | F | F | F | F | - | F | F | P | F | F | F | P | F | F | F | - | P | P | P |

P = passed, F = failed, U = unsupported, - = not run.
Blockers for every cell that did not pass: docs/conformance-blockers.md
<!-- veryn:matrix:end -->

## Build and test

Install [Rust via rustup](https://rustup.rs/). The repository selects the pinned development toolchain. It also tests the locked workspace on Rust 1.98.0. A native C toolchain is required by some dependencies.

```sh
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
```

To check the minimum version locally, install Rust 1.98.0 and run `cargo +1.98.0 test --locked --workspace`.

## Contributing

Keep each change small enough to review on its own. Use a topic branch and open a pull request with the behavior changed, tests run, and any unsupported cases. Add a regression test for behavior changes. Wait for both CI jobs to pass before merging. Use synthetic examples, not private application code or credentials, in issues and fixtures.

## License

Your choice of [MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE).

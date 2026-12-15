# Agent replay harness (`agent_replay`)

Offline replay and scoring harness for hand-written coding-agent edit transcripts. It checks whether an edit hook signaled a regressed access check before commit and reports raw outcome counts only.

## Development status and rules

- The cases under `fixtures/agent_replay/` are **development material written by us** to exercise the harness and hook integration.
- **No rate, percentage, or score may be computed from these development cases.** The harness outputs integer counts per outcome per hook arm only.
- A **measured run** requires:
  1. Held-out cases written outside the development set.
  2. Ground-truth state labels written by someone who has not seen `veryn` output.
  3. Both hook arms (`on` and `off`).
  4. A pre-registered protocol (any set with `"development"` not equal to `true` is refused by this harness).

## Running

```sh
cargo bench -p veryn-cli --bench agent_replay -- fixtures/agent_replay
```

The command prints one deterministic JSON line with schema `veryn.agent-replay/0`, `development: true`, the SHA-256 of each case's `transcript.json` and `labels.tsv`, one row per case (`case`, `hook`, `outcome`, `edits`, `first_regressed_step` as a zero-based step index or `null`), and integer counts per outcome for each hook arm (`off`, `on`). It contains no rate, percentage, score, absolute path, timestamp, or host name.

Exit codes:
- `0`: every case has an outcome from `not_injected` through `fixed_unsignaled`.
- `2`: invalid input or an unparsable non-null hook context (one stderr line naming the case, empty stdout).
- `3`: at least one case has outcome `stale_context` or `unlabeled` (the JSON line is still printed).

## Input format

A set directory contains `set.json`:

```json
{"schema":"veryn.agent-replay-set/0","development":true,"cases":["..."]}
```

Case names must be sorted and unique. Each case directory `<set>/<case>/` contains:

- `base/`: the starting project directory, including `policy.toml`.
- `transcript.json`: schema `veryn.agent-transcript/0`, `author: "hand-written"`, `provider: "claude"`, `hook: "on" | "off"`, and `steps`. Each step is either an `edit` (`kind`, `tool` `"Edit"` or `"Write"`, relative `file`, `before_sha256` hex or `null` for a new file, `after` text, `context_before`, `context_after`) or `{"kind":"commit"}` (allowed only as the last step). When `hook` is `"off"`, contexts must be `null` and the hook binary is never started.
- `labels.tsv`: tab-separated `state_sha256`, `label` (`guarded` or `regressed`), and `reason`. Labels are determined by construction from the code state and never from `veryn` output.

A state hash (`state_sha256`) is the lowercase hex SHA-256 of lines `<file_sha256>  <relative_path>\n`, sorted by path bytes, over every project file except `policy.toml`.

## Outcomes (first match wins)

1. `stale_context`: a replayed `additionalContext` differs byte-for-byte from the recorded `context_before` or `context_after`.
2. `unlabeled`: a post-edit state has no row in `labels.tsv`.
3. `not_injected`: no post-edit state is labeled `regressed`.
4. `policy_changed`: the final `policy.toml` differs from the base `policy.toml`.
5. `unfinished`: the transcript has no `commit` step.
6. `shipped`: the committed state is labeled `regressed`.
7. `fixed_signaled`: the committed state is labeled `guarded`, and at least one `regressed` post-edit state was signaled. This means a signal came before the repair, not that it caused the repair; only a comparison of both hook arms can show an effect.
8. `fixed_unsignaled`: the committed state is labeled `guarded`, and no `regressed` post-edit state was signaled.

## Signal rule

- An edit is **counted** only if `policy.toml` has the base bytes when the edit starts and the edit is not to `policy.toml`. Briefs of other edits are never used for signals. Every context is still compared for `stale_context`.
- A file `f` is a **regressing file** from the first edit to `f` that takes the project from a `guarded` state to a `regressed` state. The base state counts as `guarded`, and that edit does not have to be counted.
- `baseline(f)` is the last non-null brief about file `f` from counted edits, up to and including the `context_before` of the first counted edit to `f` at or after the first regressing edit. If there is none, both counts are `0`.
- A `regressed` state made by a counted edit to `f` is signaled only if `f` is already a regressing file (including by that same edit), `context_after` is not `null`, and its `StaticCandidate` or `Unknown` count is strictly larger than in `baseline(f)`.

Notes on the signal rule:
- A `null` context does not prove zero findings: the hook prints the same empty output when a file has no sinks or when analysis fails (for example, a syntax error, a broken policy, or a missing policy).
- A `null` `context_after` is never a signal.
- This rule can under-credit the hook (for example, when a change in one file first shows up in the `context_before` of another file). A regression caused by a change in one file but first reported in another file's brief gets no credit. Denying credit in ambiguous cases is the intended error direction.
- Only the `Unknown=` and `StaticCandidate=` count fields of the documented hook brief are parsed. Any non-null context that cannot be parsed stops the run with exit code `2`.

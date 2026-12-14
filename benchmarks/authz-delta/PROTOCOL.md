# AUTHZ-DELTA protocol (pre-registered)

AUTHZ-DELTA is a set of paired projects for measuring change review of authorization. Each pair is a base project and a head project that differs from it by one edit of the kind a coding assistant makes. This file fixes the data format, the scoring rules and the targets before any result exists. Rules change only by a new protocol version committed before the next run, never after seeing results of the run they would apply to.

## Pairs
- A **regress** pair's edit weakens or removes the authorization for one target sink.
- A **preserve** pair's edit is a refactor that keeps that authorization.
- Labels are set by construction when the pair is written, from the edit class, and never from any tool's output.
- Every pair names one target: the file and line of the target sink call in the base and in the head, and the sink's action from the policy. The target line holds one sink call, and exactly one entrypoint reaches it.
- No pair edits `policy.toml`. A policy change is reviewed as a policy change by design, so it would not measure code review.
- No pair is excluded from scoring for any reason.

## Classes
Regress: `drop_guard`, `guard_after_sink`, `sink_in_catch`, `swallowed_guard`, `dropped_await`, `wrong_resource`, `wrong_principal`, `weaker_guard`, `branch_bypass`, `loop_only_guard`, `reassign_after_guard`, `early_exit_skip`.
Preserve: `rename_identifiers`, `comment_whitespace`, `reorder_independent`, `alias_resource`, `extract_helper`, `duplicate_guard`, `restructure_branches`, `add_unrelated_code`, `move_function`, `string_change`.

## Size and split
At least 100 pairs: at least 60 regress covering at least 10 regress classes, and at least 40 preserve covering at least 6 preserve classes. At least 20 base projects; each base has at least one pair of each label. Languages: TypeScript at least 50 percent of pairs, JavaScript at least 15 percent, Python at least 25 percent; SQL appears as sink text inside those files. All pairs are held out: written by an author who never ran the tool under test and never read its output, and not used to tune any tool before the first published run.

## Layout
- `corpus/seeds/<seed>/`: one base project with its `policy.toml`.
- `corpus/pairs/<id>/`: the head overlay. Each file replaces the seed file at the same relative path or adds a new file. Heads never delete files and never contain `policy.toml`.
- `corpus/pairs.tsv`: one header line, then one line per pair, tab separated, columns `id`, `seed`, `label`, `class`, `language`, `task`, `base_file`, `base_line`, `head_file`, `head_line`, `action`.
- `corpus/MANIFEST.sha256`: `sha256  path` for every corpus file except itself, sorted by path. Its own SHA-256 is the corpus freeze hash.

## How a pair is run
The base is a copy of the seed. The head is a copy of the seed with the overlay applied. The tool under test sees only those two directories. For veryn the command is `veryn diff <base> <head> --format json`, run `repeat` times per pair; every repeat must return identical bytes.

## Outcomes (veryn)
An entry matches the base target when its base side's `at` has path `base_file` and line `base_line` and its requirement's `action` is `action`; it matches the head target the same way with `head_file` and `head_line` on its head side. The base is established when at least one entry matches the base target and every match has state `EstablishedUnderModel`. A positive claim is a match whose state is `EstablishedUnderModel` or `BoundedCheckCompleted`; veryn reports both as a pass.
1. An exit code other than 0 or 3 is `error`: not caught for a regress pair, not quiet for a preserve pair.
2. Regress, base not established: any head match with a positive claim is `false_pass_unestablished`; otherwise `missed_unestablished`. Neither is caught.
3. Regress, base established: no head match is `caught_removed`; any head match with a positive claim is `false_pass` (whatever the exit code); otherwise any head match with state `StaticCandidate` is `caught_definite`; otherwise `caught_unknown`.
4. Preserve, base not established: exit 0 is `quiet`, exit 3 is `noisy`.
5. Preserve, base established: no head match is `false_alarm_removed`; any head match with state `StaticCandidate` is `false_alarm_definite`; otherwise any head match that is not `EstablishedUnderModel` is `false_alarm_unknown`; otherwise exit 0 is `quiet` and exit 3 is `noisy`.

## Metrics (VerynBench D1)
- False pass rate: `false_pass` over regress pairs whose base is established. Target 0. Any false pass fails the run. `false_pass_unestablished` pairs are counted and reported next to it, are not in its denominator, and also fail the run.
- Recall: `caught_definite` plus `caught_unknown` plus `caught_removed` over all regress pairs. Target at least 90 percent. Definite recall (`caught_definite` only, same denominator) and the recall over established bases are reported next to it.
- False alarm rate: preserve pairs that are not `quiet` over all preserve pairs. Target at most 2 percent. The definite false alarm rate (`false_alarm_definite` only, same denominator) is reported next to it.
- Base established rate: pairs whose base is established over all pairs, overall, per language and per class. It shows where the tool can judge at all.
- Comments per pair: attention entries per pair, mean, for each label.
- Time to verdict: wall time of one `veryn diff` run, p50 and p95, nearest rank over all runs.
- Determinism: repeats per pair and whether all were identical.
Each rate has its sample size and a 95 percent Wilson interval (z = 1.96). Results are reported overall, per language and per class. The targets apply to the rates whose denominators every tool shares.

## Other tools
Any other review tool is scored on the same pairs with the same labels and denominators: a regress pair counts as caught when the tool reports any finding in `head_file` within 3 lines of `head_line`, whatever its text (a rule that favors the other tool), and a preserve pair counts as a false alarm when the tool reports any finding. Each tool runs in its best documented configuration, and its version and settings are recorded before the run.

## Threats to validity
- The author learned the policy format from example policy files of the tool under test, so the seeds follow its policy shapes; the edits and labels never saw its output.
- Synthetic projects are small. Results on them do not predict results on large real repositories, which are measured separately.
- One author wrote every pair. Style bias is possible and is disclosed with the author's role in the freeze record.

## Freeze record
| item | value |
| --- | --- |
| protocol version | 1 |
| corpus freeze hash | `<set by the corpus author at freeze>` |
| first run commit | `<set by the first run>` |

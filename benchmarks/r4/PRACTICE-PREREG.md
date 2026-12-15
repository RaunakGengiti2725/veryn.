# R4 recall-first practice pre-registration

Registered on 2026-12-15 (UTC) before any generator pass or judge call of this protocol on any pull request. After a result exists, text above `## Amendments` is not edited and any change is recorded as a dated amendment. This document extends the [VerynBench pre-registration](../PREREGISTRATION.md) and reuses the judge settings of its amendments A2 and A3. It applies to the Martian Code Review Bench dataset pinned at commit `e0891d4e1223461ed592be4d3f26d852f3b16b9a`.

## Dataset

The dataset is Martian Code Review Bench at commit `e0891d4e1223461ed592be4d3f26d852f3b16b9a`, upstream path `offline/golden_comments/`. The core profile categories are `bug`, `security`, `concurrency`, `data`, `api`, `perf`, `test_gap`, and `doc_defect`.

| Golden file | Language | SHA-256 | PRs | Core goldens | All goldens |
|---|---|---|---|---|---|
| cal_dot_com.json | TypeScript | f8d88e88392b4349c418ea844fce5d19b29b48c5ebc34a1501d849f126478750 | 10 | 37 | 41 |
| discourse.json | Ruby | d5d8d02f32823d7196333f463d6a154b3ac55da93ef3bb067464dff88918c854 | 10 | 38 | 41 |
| grafana.json | Go | beeb065e0127232b663a68d174be5223ef0cf6068541306cd30e4bac72bab04b | 10 | 25 | 25 |
| keycloak.json | Java | aa89db36f36fe61bf86d367e8b07dfc9aec291a08cdbf3ef4c4d5bf5305b413d | 10 | 25 | 30 |
| sentry.json | Python | 02342962b0d11a9ba190401e066a2c4e5d58c5ca561ca10d812194069b4a7d01 | 10 | 33 | 36 |

Total PRs: 50.
Total core goldens: 158.
Total goldens: 173.

## PR list

| Stratum | PR URL | Core goldens | All goldens |
|---|---|---|---|
| cal_dot_com | https://github.com/calcom/cal.com/pull/10600 | 4 | 5 |
| cal_dot_com | https://github.com/calcom/cal.com/pull/10967 | 5 | 6 |
| cal_dot_com | https://github.com/calcom/cal.com/pull/11059 | 9 | 9 |
| cal_dot_com | https://github.com/calcom/cal.com/pull/14740 | 6 | 6 |
| cal_dot_com | https://github.com/calcom/cal.com/pull/14943 | 2 | 2 |
| cal_dot_com | https://github.com/calcom/cal.com/pull/22345 | 1 | 2 |
| cal_dot_com | https://github.com/calcom/cal.com/pull/22532 | 4 | 4 |
| cal_dot_com | https://github.com/calcom/cal.com/pull/7232 | 3 | 3 |
| cal_dot_com | https://github.com/calcom/cal.com/pull/8087 | 1 | 2 |
| cal_dot_com | https://github.com/calcom/cal.com/pull/8330 | 2 | 2 |
| discourse | https://github.com/ai-code-review-evaluation/discourse-graphite/pull/1 | 4 | 4 |
| discourse | https://github.com/ai-code-review-evaluation/discourse-graphite/pull/10 | 7 | 7 |
| discourse | https://github.com/ai-code-review-evaluation/discourse-graphite/pull/2 | 1 | 2 |
| discourse | https://github.com/ai-code-review-evaluation/discourse-graphite/pull/3 | 3 | 3 |
| discourse | https://github.com/ai-code-review-evaluation/discourse-graphite/pull/4 | 8 | 8 |
| discourse | https://github.com/ai-code-review-evaluation/discourse-graphite/pull/5 | 3 | 3 |
| discourse | https://github.com/ai-code-review-evaluation/discourse-graphite/pull/6 | 1 | 1 |
| discourse | https://github.com/ai-code-review-evaluation/discourse-graphite/pull/7 | 3 | 5 |
| discourse | https://github.com/ai-code-review-evaluation/discourse-graphite/pull/8 | 6 | 6 |
| discourse | https://github.com/ai-code-review-evaluation/discourse-graphite/pull/9 | 2 | 2 |
| grafana | https://github.com/grafana/grafana/pull/103633 | 3 | 3 |
| grafana | https://github.com/grafana/grafana/pull/106778 | 2 | 2 |
| grafana | https://github.com/grafana/grafana/pull/107534 | 1 | 1 |
| grafana | https://github.com/grafana/grafana/pull/76186 | 3 | 3 |
| grafana | https://github.com/grafana/grafana/pull/79265 | 5 | 5 |
| grafana | https://github.com/grafana/grafana/pull/80329 | 2 | 2 |
| grafana | https://github.com/grafana/grafana/pull/90045 | 3 | 3 |
| grafana | https://github.com/grafana/grafana/pull/90939 | 2 | 2 |
| grafana | https://github.com/grafana/grafana/pull/94942 | 2 | 2 |
| grafana | https://github.com/grafana/grafana/pull/97529 | 2 | 2 |
| keycloak | https://github.com/ai-code-review-evaluation/keycloak-greptile/pull/1 | 1 | 2 |
| keycloak | https://github.com/keycloak/keycloak/pull/32918 | 2 | 2 |
| keycloak | https://github.com/keycloak/keycloak/pull/33832 | 3 | 4 |
| keycloak | https://github.com/keycloak/keycloak/pull/36880 | 4 | 5 |
| keycloak | https://github.com/keycloak/keycloak/pull/36882 | 2 | 2 |
| keycloak | https://github.com/keycloak/keycloak/pull/37038 | 2 | 2 |
| keycloak | https://github.com/keycloak/keycloak/pull/37429 | 3 | 5 |
| keycloak | https://github.com/keycloak/keycloak/pull/37634 | 4 | 4 |
| keycloak | https://github.com/keycloak/keycloak/pull/38446 | 2 | 2 |
| keycloak | https://github.com/keycloak/keycloak/pull/40940 | 2 | 2 |
| sentry | https://github.com/ai-code-review-evaluation/sentry-greptile/pull/1 | 4 | 4 |
| sentry | https://github.com/ai-code-review-evaluation/sentry-greptile/pull/2 | 4 | 4 |
| sentry | https://github.com/ai-code-review-evaluation/sentry-greptile/pull/3 | 3 | 3 |
| sentry | https://github.com/ai-code-review-evaluation/sentry-greptile/pull/5 | 6 | 6 |
| sentry | https://github.com/getsentry/sentry/pull/67876 | 3 | 3 |
| sentry | https://github.com/getsentry/sentry/pull/77754 | 2 | 4 |
| sentry | https://github.com/getsentry/sentry/pull/80168 | 3 | 3 |
| sentry | https://github.com/getsentry/sentry/pull/80528 | 2 | 2 |
| sentry | https://github.com/getsentry/sentry/pull/93824 | 5 | 5 |
| sentry | https://github.com/getsentry/sentry/pull/95633 | 1 | 2 |

URL list SHA-256: `7b19ad2a48f3c81e3501d5124eb346b2583f0f32429453bfeecd4e98a9e8373c`.

## Practice set

Each stratum is the golden file name without `.json`: `cal_dot_com`, `discourse`, `grafana`, `keycloak`, and `sentry` (TypeScript, Ruby, Go, Java, and Python respectively). The selection key of a pull request is the lowercase hexadecimal SHA-256 digest of the UTF-8 bytes of the seed, followed by one newline (`0x0A`), followed by the pull request URL exactly as written in the golden file, with no JSON and no trailing newline. In each stratum, the two pull requests with the smallest selection keys in ascending byte order form the 10-PR practice set. The seed and selection rule are fixed before observing counts and are not adjusted after.

Seed: `e0891d4e1223461ed592be4d3f26d852f3b16b9a:r4-practice`.

| Stratum | PR URL | Selection key | Core goldens | All goldens |
|---|---|---|---|---|
| cal_dot_com | https://github.com/calcom/cal.com/pull/7232 | 1c4138a7244355e0b3c5841935a5e0d20e7529ebc40da09fd356b63f965cb961 | 3 | 3 |
| cal_dot_com | https://github.com/calcom/cal.com/pull/14943 | 3cbbfcead8c73c06c000b5360beeca85387b8d816a084784c723676b121aa79e | 2 | 2 |
| discourse | https://github.com/ai-code-review-evaluation/discourse-graphite/pull/10 | 08132c644f28804f197ef165ee0646762c27e3effd7b5252d9cf6a4ee8af359d | 7 | 7 |
| discourse | https://github.com/ai-code-review-evaluation/discourse-graphite/pull/5 | 3dc716cd3af4c1b9a57ac2bfbd85f69cb8f217cf744f826f3f70020d2f697ba9 | 3 | 3 |
| grafana | https://github.com/grafana/grafana/pull/90045 | 039c6ebc4fd286e706b8f2d5db48b17b2c7a9530cf7ce37be4156d4d65c900f5 | 3 | 3 |
| grafana | https://github.com/grafana/grafana/pull/94942 | 0d30107b8bf8b2f72775daa91a70c59fda1105a40ab668bde468445c8762c4ea | 2 | 2 |
| keycloak | https://github.com/keycloak/keycloak/pull/37634 | 02fc634cec065cc750945968ac04d2a20c8484373fe00c340202d302e200b2e3 | 4 | 4 |
| keycloak | https://github.com/ai-code-review-evaluation/keycloak-greptile/pull/1 | 0aae5b86e0a0c25e59e690d91cdb7035f3da4169bc2d3804c5839eefe5e0754a | 1 | 2 |
| sentry | https://github.com/ai-code-review-evaluation/sentry-greptile/pull/3 | 10ff859a596ba36ed2faae1ef1c274e97de6ea3cbd9abf978c0cdef64428705e | 3 | 3 |
| sentry | https://github.com/ai-code-review-evaluation/sentry-greptile/pull/5 | 1dd8411c1e085c8ef91cf770f7060766ebd95a7152b19fecddf027f50beaeaa5 | 6 | 6 |

Practice core goldens: 34.
Bar: 25 of 34 core goldens (73.0 percent, rounded up).

## Scored set

The dataset has no pull request outside the 50 it scores, so the 10 practice pull requests above are held out from scoring. The headline B2 score for every tool, veryn included, is computed on the remaining 40 pull requests, with competitor scores on the same 40 recomputed from the dataset's saved verdicts without new judge calls. The score on all 50 is shown beside it, labeled as including the 10 practice pull requests. The 40 scored pull requests are the PR list minus the practice set.

## Generator passes

| Pass | Engine | Command | Input | Focus | Item cap | Prompt file | Prompt SHA-256 |
|---|---|---|---|---|---|---|---|
| P1 | Claude Code CLI | `claude -p --safe-mode --no-session-persistence --tools= --model claude-opus-5-5` | whole diff | any defect | 10 | prompts/p1-whole.txt | a8c46535789920237dd5fc2e3a0e9eee6fcda910b085701031f7c724dd39aa03 |
| P2 | Claude Code CLI | `claude -p --safe-mode --no-session-persistence --tools= --model claude-opus-5-5` | one file's diff | any defect in that file | 3 | prompts/p2-file.txt | 659ded9476549f7ff7d42e1ac881a24adb702fe2aeebd6c3b0edbb8e3a701b92 |
| P3 | Claude Code CLI | `claude -p --safe-mode --no-session-persistence --tools= --model claude-opus-5-5` | whole diff | risk checklist | 10 | prompts/p3-risk.txt | d3ba7cb1ac2004753b7ce8db6950a493053b45d4d9f3d3c539ecfe8d452f96ea |
| P4 | Codex CLI | `VERYN_R4_CODEX_CMD` | whole diff | any defect | 10 | prompts/p1-whole.txt | a8c46535789920237dd5fc2e3a0e9eee6fcda910b085701031f7c724dd39aa03 |

Passes are independent, and no pass sees another pass's output. Each input receives one call with no retries. A call that the provider refuses because of a usage limit, as defined in amendment A3, returns no reply: the refusal is kept and counted, the round pauses, and the same call is made after the limit resets. Every pass runs in an empty directory without tools, so it sees only its prompt. Prompt slots are filled in one step, so slot names that appear inside a title, description or diff are left as they are. P2 runs once per changed file, up to at most 12 files per pull request chosen by changed-line count descending with ties broken by path in byte order, and any skipped files are reported. P4 has no default command. Its command must run read-only, with web search and network access for tools turned off. Its exact command line and `--version` output are recorded in the input manifest before the first call and cannot change without an amendment. A reply is parsed as the first top-level JSON array; a reply without one counts as zero candidates and is reported as a generator failure. Items past the pass's item cap are dropped in reply order and counted, and each item's `body` is the candidate text given to the judge. Replies are cached by the SHA-256 of the command line, a newline, and the filled prompt, and are published as recorded.

Candidates per PR at most: 66 (10 + 12 x 3 + 10 + 10).

## Inputs

For each practice pull request, the run step fetches the pull request title, description, and unified diff from the listed URL. Third-party code is not committed to this repository. Before the first generator call, a manifest `benchmarks/r4/inputs.tsv` is committed with URL, base commit, head commit, SHA-256 of the diff, SHA-256 of the description, and fetch time in UTC. For diffs over 200,000 bytes, P1, P3, and P4 receive whole file sections in diff order up to 200,000 bytes and the omitted files are reported; P2 skips any file section over 100,000 bytes and reports it. A pull request whose inputs cannot be fetched stays in the practice set and its goldens count as missed; no pull request is replaced.

## Judge

The judge is the one in amendments A2 and A3 of the main pre-registration: the A3 default `VERYN_JUDGE_CMD`, the exact `JUDGE_PROMPT` (template SHA-256 `43882bd12af0f8f41cd284ff1dc248919f06895e25cdcd7fd50d7a80c53214fc`), the A3 reply rules, and a cache by SHA-256 of the filled prompt. A failed or unparsed judge reply counts as no match and is not retried in the round. A refused call is handled as A3 describes and does not count toward the budget. As a precondition, the A2 calibration must have run and met kappa of at least 0.600; otherwise no practice judge call is made. Pairs are evaluated in a fixed order: practice pull requests in table order; for each pull request, core goldens in golden-file order; for each golden, candidates in pass order P1, P2, P3, P4 and reply order within a pass. Judging a golden stops at its first match because recall needs one match and precision is not measured by this protocol.

Judge budget per round: 2244 calls (34 x 66, the worst case).

## Metric and bar

Candidate recall is the number of core goldens in the practice set matched by at least one candidate of the pass union, divided by 34, pooled across all 10 practice pull requests. Results are reported as the goldens first matched by each pass, per prefix union (P1; P1+P2; P1+P2+P3; P1 to P4), and per stratum and language, along with candidates per pull request per pass, generator failures, dropped items, truncations, judge calls, and judge failures. The bar is met when matched is at least 25 using integer comparison with no rounding. Precision is not a criterion here; candidate counts are reported because the later verifier gate must remove false positives without losing a match.

## Stop rule

A round consists of running all four passes on all 10 practice pull requests, followed by the judge. If some prefix of P1, P2, P3, P4 meets the bar, the shortest such prefix, with its prompts and commands, becomes the frozen generator for the scored run. If no prefix meets the bar, or if the round is incomplete for any reason, R4-0 fails: no scored B2 run of arm C and no verifier-gate result counts toward RQ2, and the generator must be redesigned through a dated amendment registered before the next round. A pause for a usage limit does not make a round incomplete. At most 3 rounds are allowed in total. The practice set, the judge, N (34), and B (25) never change between rounds. Every round's numbers are published, failures included. After 3 failing rounds the result is reported as measured, and any change to the target requires a new registration rather than a quiet lowering.

## Comment cap

Practice rounds apply no per-PR comment cap because candidate recall is measured before any gate or cap. The scored B2 run reports arm C both uncapped and capped at 3 comments per pull request (RQ6); both views are registered here so neither is chosen after seeing results. A 3-comment cap limits recall to 121 of 158 core goldens on all 50 pull requests and to 95 of 124 on the 40 scored ones.

## Firewall

No generator call and no judge call of this protocol runs on any pull request outside the practice table. The run step refuses any other URL, and the scored pull requests meet the generator only in the scored run.

## Threats to validity

With 34 core goldens over 10 pull requests, one golden represents about 100/34 percentage points (roughly 2.94 points), so a pass on 10 pull requests is evidence rather than proof. The golden set appears to have been built from tool outputs, so a real finding outside it counts against a tool. Our judge is not Martian's judge. Generator replies are not deterministic, so replies are cached and published as recorded. The pull requests are public and older than the models, so a model may have seen them, their fixes or their review comments in training. This can affect every tool in the comparison.

## Amendments

None.

# VerynBench pre-registration

Registration date: 2026-12-14 (UTC). This file was merged before any run of the comparison tracks below. After a result exists, the text above `## Amendments` is not edited; changes are added as dated amendments. See the [VerynBench rules](README.md#rules).

## Research questions and targets

| ID | Question | Metric | Dataset | Target |
|---|---|---|---|---|
| RQ1 | Does veryn detect authorization regressions without flagging clean changes? | Paired detections, recall, false alarms and false passes | B1 and held-out B4 | At least 25 of 30 paired detections on B1; at least 90 percent recall and at most 2 percent false alarms on held-out B4; 0 false passes |
| RQ2 | How accurately does arm C review changes across bug categories? | Precision, recall and F2 | B2 | At least 85 percent precision and at least 60 percent recall; report F2 |
| RQ3 | How soon does the author get feedback? | p95 verdict time and time to first pull-request comment | B4 | p95 under 40 ms on a 5,000-file repository; comment in under 30 seconds |
| RQ4 | How much model work does each verdict require? | Model tokens per verdict and per pull request | B1, B2 and B4 | 0 model tokens for every deterministic verdict; report generator tokens separately |
| RQ5 | Do reruns produce the same findings? | Rerun agreement | B1, B2 and B4 | Identical findings across 10 reruns |
| RQ6 | Do authors act on a short review? | Comments per pull request and acted-on rate | Shadow-mode pull requests | At most 3 comments per pull request and at least 60 percent acted-on rate in shadow mode |

## Datasets

We use each dataset exactly as published, including its scoring rules where they are published. BAC-Bench has published no matcher, so B1 uses the matcher pre-registered under `## Metrics and scoring`.

**B1. BAC-Bench** covers 30 broken-access-control advisories in 25 web applications. A case counts as detected only when the finding is present on the vulnerable commit and gone on the fixed commit. Three advisories form the development set: actualbudget-actual (`bac-bench::actualbudget-actual-qmjj-p7m9`), outline (`bac-bench::outline-ghsa-23jj-rp48-w7q7`) and n8n (`bac-bench::n8n-ghsa-gq57-v332-7666`). We may run veryn on these during development; every other case is evaluation-only. Any later use of another case during development is recorded as a dated amendment before that use, and the case moves to the development set. We report all 30 cases and, separately, the other 27.

**B2. Martian Code Review Bench (offline)** covers 50 pull requests with 173 human-verified reference comments. Each of three judge models matches review findings to reference comments. We report precision, recall and F2 for each judge.

**B3. Martian online** is not scheduled. It scores reviews of fresh public pull requests by the fraction of comments that authors act on.

**B4. VerynBench** includes S1, S2 and P1 through P4, scored under the [suite rules](README.md), plus held-out AUTHZ-DELTA. For the latter, we use the protocol in `authz-delta/PROTOCOL.md` (publication pending).

**B5. Language-specific benchmarks** cover C, C++ and Rust with SecPRBench and Java with OWASP Benchmark. As language support expands, we use each suite's scorer to compare findings with its labeled cases.

## Dataset pins

| Dataset | Source | Version or commit | Retrieved (UTC) | Case list sha256 |
|---|---|---|---|---|
| B1 | https://github.com/avduarte333/Absentia data/authz_instances.jsonl | 80e30361ebe3d6a779886ecb42a8ecbe7e75a561 | 2026-12-14 | c630f6c4b2b576ac893797a5d3ca4a3df93aa4e22f83d20226080ba748a58607 |
| B2 | pending | pending | pending | pending |
| B4 | pending | pending | pending | pending |

B1 has no licence file upstream. We use it for evaluation only, publish case ids, our matcher and our outputs, and do not redistribute its records. The normalized copy we read (cases.jsonl, sha256 7108090a0c75cbd53a9709fd374015b196f22a510ebbd5e339ecf33cd91e050d) matches these records.

We fill each row in its own commit before the first run on that dataset.

## Arms

- **A, deterministic only:** veryn runs without a model (0 model tokens).
- **B, model only:** the same generator as in C proposes findings without a verifier.
- **C, verifier-gated:** veryn includes arm A's findings and labels each generator proposal verified, refuted or unverifiable. We drop refuted findings and cap and mark unverifiable ones.

We will run B and C only after their design document exists. We report model tokens or local-model compute for B and C per pull request, separately from the 0-token claim for A.

## Metrics and scoring

Precision (P) is the fraction of reported findings that match a reference issue. Recall (R) is the fraction of reference issues found. We calculate `F2 = 5PR / (4P + R)`. For B1, we count paired detections across both commits of each advisory.

We report false alarms per clean pull request and the percentage of clean pull requests with at least one false alarm. A false pass occurs when veryn declares a violated obligation established. Unknown is reported as its own count; it is never counted as a detection or as a clean result.

We count comments and model tokens per pull request. We measure time to verdict from the edit and time to first comment from the push. For rerun agreement, we compare each rerun's findings with the initial set on identical inputs.

### B1 matcher

- A finding is an obligation whose state is StaticCandidate, ReproducedViolation or ReproducedRegression in the output of `veryn analyze <checkout> --coverage --format json`.
- Scope: a case is scored only through findings, and every veryn finding is an authorization obligation; a case whose expected CWEs share nothing with 284, 285, 639, 862 and 863 counts as not detected.
- Detected (vulnerable commit): at least one finding whose file equals a `sink_locations` file of the case (repository-relative path, exact match) and whose line lies inside that entry's `line_start` to `line_end` range. This exact-range rule is primary. We also report, as a secondary number only, the same rule with the range widened by 5 lines on each side.
- Gone (fixed commit): no finding and no Unknown obligation in any `sink_files` file of the case.
- Paired: detected and gone. An Unknown at the ground truth is never detected and never gone.
- Each case's verdict, the matched finding id and line, and every Unknown cause in the sink files are published with the score.

## Comparison rules

We use only published leaderboards or papers for comparator values. We cite each URL and retrieval date in `## Dataset pins` or a dated amendment. The dataset authors report, in the Absentia README at commit 80e30361ebe3d6a779886ecb42a8ecbe7e75a561 (retrieved 2026-12-14), 19 of 30 cases detected on vulnerable commits and 17 of 30 paired. RQ1 compares our paired count with 17.

We use each comparator's best documented settings. We need the maintainer's explicit approval before any run that installs another product, applies to its programs or costs money. We publish the data, scorer, raw outputs and categories where veryn loses.

No sentence in this repository says veryn beats or replaces a named product unless a harness-measured result on a stated benchmark supports it.

## Threats to validity

- **Training-data leakage:** To check for memorization of static cases, we use held-out AUTHZ-DELTA and, when scheduled, fresh B3 pull requests.
- **Judge-model bias:** We report all three B2 judges separately.
- **Dataset bias:** We compare our own held-out set with neutral public datasets and separate case authorship from evaluation.
- **Language coverage:** We report scores by language so that aggregate scores cannot hide gaps in support.

## Amendments

A1 (2026-12-14, before any run on any dataset): filled the B1 pin; pre-registered the B1 matcher because the dataset publishes none; replaced a past-tense pilot sentence with the development set (khoj replaced by n8n, a TypeScript case, because veryn analyze reads TypeScript only today); recorded the published B1 baseline (19 of 30 detected, 17 of 30 paired).

**A2. B2 offline comparison and judge calibration**

This amendment supersedes the pending B2 pin and the three-judge procedure
for new runs. Use Martian Code Review Bench at
`e0891d4e1223461ed592be4d3f26d852f3b16b9a` and its published Opus 4.5
evaluations as the reference. [Provenance](martian/e0891d4/PROVENANCE.md)
lists the inputs. Pool all PRs before scoring. A matched in-profile golden
is a TP and an unmatched one is an FN. A candidate is an FP only when
neither it nor any duplicate sibling matched any golden. A match outside
the profile does not add a TP or an FP. Compute F2 from unrounded counts
and round metrics to the nearest permille, with ties rounded up.

Use `VERYN_JUDGE_CMD`, default `claude -p --model claude-sonnet-5-5`,
with the exact `JUDGE_PROMPT` from `offline/code_review_benchmark/step3_judge_comments.py`
(template SHA-256 `43882bd12af0f8f41cd284ff1dc248919f06895e25cdcd7fd50d7a80c53214fc`).
Cache each response by SHA-256 of the filled prompt. Make no more than
200 calls. Do not change models or retry a failed calibration without
another preregistration.

Use the dataset commit string as the seed. The three reference tools are
the three slugs pinned in `martian_scores_reproduce_published`, in test
order. Select 100 pairs from recorded true-positive matches and 100 from
false-positive candidates paired with a golden on the same PR. For each
class, cycle through tools, and within each tool cycle through PRs in URL
order, skipping exhausted strata. Within each stratum take distinct pairs
in ascending SHA-256 order of the compact UTF-8 JSON array
`[seed, tool, PR URL, golden text, candidate text]`.

Report the two-by-two table, raw agreement, failures and Cohen's kappa.
Count failed or unparsed replies as disagreements, never discard them.
Require kappa of at least 0.600 before proceeding. Defer the comparison
until the agent review brief is complete. Score all tools with the same
judge and show Martian's published scores alongside the new scores.
The headline target is the highest core F2 in that same run, not a score
from a different judge. For context, the pinned Opus 4.5 leader scored
65.1; the spread across the three published judges reaches 8.3 F2 points.

**A3. B2 judge isolation, refused calls and the RQ2 target**

2026-12-15, before any judge call and before any review pass. A2 stands
except where this amendment changes it.

Judge command. The default `VERYN_JUDGE_CMD` is now
`claude -p --safe-mode --no-session-persistence --tools= --system-prompt-file system.txt --model claude-sonnet-5-5`.
It runs in a directory that holds only `system.txt`, which contains the
system message Martian sends: `You are a precise code review evaluator. Always respond with valid JSON.`
Personal instructions, plugins, hooks and tools are turned off. The model and
the prompt template are unchanged. Martian sets temperature 0; this
command cannot set it.

Replies. As in Martian's script, remove one leading code fence and read
`match`, which must be a JSON boolean. Martian asks again when a reply
does not parse. We do not. Any failed or unparsed reply counts as a
disagreement and leaves the calibration without a score.

Refused calls. A call that the provider refuses because of a usage limit
returns no judgment. Keep the refusal on disk, stop, and send the same
prompt again on the next run. Report the number of refusals. The limit
of 200 counts every call that was not refused. Those calls are made once,
even if they fail or are interrupted.

RQ2 target. In addition to the RQ2 precision and recall floors, core F2
must be at least 10 points above the highest core F2 of any other tool
in the same scoring run. The headline score uses the 40 pull requests
that remain after holding out the 10 practice pull requests listed in
`benchmarks/r4/PRACTICE-PREREG.md`. Every tool is scored on the same 40.
The score on all 50 is shown beside it, labeled as including the practice
pull requests.

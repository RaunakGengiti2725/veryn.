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

We use each dataset exactly as published, including its scoring rules.

**B1. BAC-Bench** covers 30 broken-access-control advisories in 25 web applications. A case counts as detected only when the finding is present on the vulnerable commit and gone on the fixed commit. We used the actualbudget-actual, outline and khoj advisories as development cases in a pilot before registration. We report all 30 cases and, separately, the other 27.

**B2. Martian Code Review Bench (offline)** covers 50 pull requests with 173 human-verified reference comments. Each of three judge models matches review findings to reference comments. We report precision, recall and F2 for each judge.

**B3. Martian online** is not scheduled. It scores reviews of fresh public pull requests by the fraction of comments that authors act on.

**B4. VerynBench** includes S1, S2 and P1 through P4, scored under the [suite rules](README.md), plus held-out AUTHZ-DELTA. For the latter, we use the protocol in `authz-delta/PROTOCOL.md` (publication pending).

**B5. Language-specific benchmarks** cover C, C++ and Rust with SecPRBench and Java with OWASP Benchmark. As language support expands, we use each suite's scorer to compare findings with its labeled cases.

## Dataset pins

| Dataset | Source | Version or commit | Retrieved (UTC) | Case list sha256 |
|---|---|---|---|---|
| B1 | pending | pending | pending | pending |
| B2 | pending | pending | pending | pending |
| B4 | pending | pending | pending | pending |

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

## Comparison rules

We use only published leaderboards or papers for comparator values. We cite each URL and retrieval date in `## Dataset pins` or a dated amendment. We have not recorded any comparator values yet.

We use each comparator's best documented settings. We need the maintainer's explicit approval before any run that installs another product, applies to its programs or costs money. We publish the data, scorer, raw outputs and categories where veryn loses.

No sentence in this repository says veryn beats or replaces a named product unless a harness-measured result on a stated benchmark supports it.

## Threats to validity

- **Training-data leakage:** To check for memorization of static cases, we use held-out AUTHZ-DELTA and, when scheduled, fresh B3 pull requests.
- **Judge-model bias:** We report all three B2 judges separately.
- **Dataset bias:** We compare our own held-out set with neutral public datasets and separate case authorship from evaluation.
- **Language coverage:** We report scores by language so that aggregate scores cannot hide gaps in support.

## Amendments

None.

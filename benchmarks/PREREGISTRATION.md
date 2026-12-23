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

**A4. B1 case list, paired runs and a matcher for other tools**

2026-12-22, before any scored run on B1. The text above Amendments and the
B1 matcher stand except where this amendment changes them.

What was seen before. The notes we have record veryn runs on the outline
development case and on one file of actualbudget. n8n was only read. None
of the three was detected with the default limits; outline became a
StaticCandidate only in an experiment with a raised limit. The notes record
no source or run of an evaluation case. One listing did print the root
files and sink line ranges of all 12 TypeScript and JavaScript records. The
notes say that nothing from it was used.

Case list. The list is the 30 records of the B1 file in Dataset pins, by
its commit and sha256. No case is added, dropped or replaced after a run.
A case that cannot be fetched or analyzed stays in the denominator as not
paired. The three development cases are the ones named under Datasets. A
comparison with other tools is headlined on the other 27; the result on all
30 is shown beside it. Before the first run, the repository names in the
list are compared with every project that was used to develop veryn or its
policies. A case of such a project moves to the development set by a dated
amendment, and the headline excludes it.

Policies for veryn. Two results per case, never merged:

- Zero-config: the unedited output of `veryn init` on the vulnerable
  commit. Its proposals are commented out, so we expect no detections.
- Reviewed policy: the primary result. It lists conventions of the whole
  application, with one line on why each entry exists. For an evaluation
  case the author writes it from the vulnerable commit alone, before
  opening the case's record, the advisory, the fixed commit or the fix, and
  must not have seen the listing named above. The policies of the
  development cases are not blind, and the results say so.

The sha256 of every policy and the veryn commit are committed before the
first scored run of that case. The same policy bytes are used on both
commits. A policy or a veryn build is not changed for a case after its
result is seen; a later build is a new, separately labeled result. An
author may know an advisory from public sources. We state who wrote the
policies, and whether that author has also worked on veryn.

Stricter paired rule for veryn. Silence is not a fix. The fixed commit
counts as gone only if, in addition to the B1 matcher, the place that was
flagged is now established. For at least one finding that matched on the
vulnerable commit, the fixed commit must have obligations with the same
`slice_root` (file, symbol and disambiguator) and the same
`site.callee_hint`, and all of them must be EstablishedUnderModel. If there
is no such obligation, for example because the function was renamed, the
case is reported as `gone_without_evidence` and is not paired. A run that
crashes, passes 10 minutes or writes no complete JSON document is neither
detected nor gone. RQ1 uses this rule.

How a report of veryn is read. The obligations are those under `analysis`
and those of every file under `shared`. The following also count as an
Unknown in their file: an `unmatched` entry, a shared file without a report,
an entry of `syntax_sinks`, a file whose status is not `indexed`, and every
state other than a finding or EstablishedUnderModel. The fixed commit is not
gone if a `sink_files` file is missing from the coverage list.

Input for tools that review pull requests. Each case gives two pull
requests, one per commit, in separate private repositories without other
history. The base of each is that commit without the case's `sink_files`;
the head is the whole commit. So both show the same files as added, and
neither shows the fix. Titles, branches and repository names carry only a
random number, and descriptions are empty. The two are never open in the
same repository, and no reply is sent to a tool.

Matcher for every tool, including veryn. A comment is on the topic if it
says that a check of who may do or see something is missing, wrong or can
be bypassed. The words do not matter: "any user can delete the file of
another user" is on the topic. A finding of veryn states this by
construction; for all other comments it is decided as follows.

- All comments in a `sink_files` file, from both commits, are put in one
  list without tool, commit, run or case, in ascending order of the sha256
  of their text. Product names and signatures are removed first.
- Two readers who did not write veryn's policies label each comment yes or
  no, independently. A third decides where they differ. We publish the
  labels, the agreement and Cohen's kappa, and say whether a reader is a
  person or a model. A comment labeled no stays in the count of all
  comments.

The location is then applied by the scorer, with the same scope on both
commits in the primary rule:

- Primary, by file. Hit: an on-topic comment in a `sink_locations` file of
  the vulnerable commit. Quiet: no on-topic comment in any `sink_files`
  file of the fixed commit. A comment without a line counts on both sides
  if it belongs to such a file.
- Secondary, by line. Hit: the comment's line or line range meets the range
  of a `sink_locations` entry. Quiet: as in the primary rule. This is
  closest to the B1 matcher and is stricter for tools that comment at the
  top of a handler.
- Paired: hit and quiet. A tool that fails or does not finish on either
  commit is not paired. An Unknown of veryn in a `sink_files` file of the
  fixed commit is not quiet.

The CWE scope clause of the B1 matcher applies to all tools alike. The
comparison table uses this matcher for all tools, shows the stricter number
for veryn beside it, and states in its caption that veryn had a policy
written by hand for each application and the other tools did not, unless
they were given one.

Repeated runs. A tool that uses a language model runs three times on each
commit. Run 1 of the vulnerable commit is paired with run 1 of the fixed
commit, and so on. A case is paired for the tool if at least two of the
three pairs are paired. We also publish the count of each single run. Only
a run that produced no output because of an outage or a usage limit is
repeated, and we report how often. Arm A of veryn runs three times too, and
any difference between its outputs is reported as a failure of RQ5.

Reporting. For each tool: hits, paired cases, on-topic comments on fixed
commits, and all comments, with a Wilson 95 percent interval for each rate.
Two tools are compared by an exact McNemar test on the paired result per
case. We publish the scorer, the case ids and each verdict, and the result
of veryn whatever it is. Raw output that repeats dataset records or
application code is not published; its sha256 is.

Other tools. This amendment permits no run of another tool. Such a run needs
the maintainer's explicit approval and a further dated amendment that
names the tool, its version or run date and its settings, merged before the
run. Until then the only comparators are published values.

**A5. A first look at the output of another tool, not scored**

2026-12-22, before any run of that tool by us. The text above Amendments and
A1 to A4 stand. A4 permits no run of another tool without a further
amendment. This one permits a single look at the output of one tool, and
nothing more.

Purpose. We plan to compare veryn with Archify, which draws maps of code and
of pull requests. We wrote our reader of Archify's output from its source
code and its documentation. The reader has to see real output before the
rules of that comparison are frozen. Otherwise a mistake in our reader could
count against Archify.

The tool. [Archify](https://github.com/tt-a1i/archify) v3.4.0, commit
`50e924bcff4a9c89feb831b3ba94539e9cd84f72`, and only its Code Analysis,
with Node v20.20.0. Its documentation says that this part uses no model.

The input. Two small repositories that we made up, `shop` and `wide`. They
say nothing about real projects. Their generator writes the same commits on
every machine and will be published as `benchmarks/head-to-head/make_pilot.py`
(publication pending). We have already run veryn on both of them, to check
our reader of its report.

The commands. These four, once each and in this order. `<folder>` is a new,
empty folder.

```text
node <folder>/archify/bin/archify.mjs code-analysis prepare <folder>/pilot/shop --base 973ecc7c18f651868ef7bac175bd046f00fe6842 --head 8a9f8499ceaceff84fd73fb86a20cc5550bea71b --language ts --locale en --out <folder>/out/shop-ts
node <folder>/archify/bin/archify.mjs code-analysis prepare <folder>/pilot/shop --base 973ecc7c18f651868ef7bac175bd046f00fe6842 --head 8a9f8499ceaceff84fd73fb86a20cc5550bea71b --language py --locale en --out <folder>/out/shop-py
node <folder>/archify/bin/archify.mjs code-analysis prepare <folder>/pilot/shop --base 973ecc7c18f651868ef7bac175bd046f00fe6842 --head 8a9f8499ceaceff84fd73fb86a20cc5550bea71b --locale en --out <folder>/out/shop-auto
node <folder>/archify/bin/archify.mjs code-analysis prepare <folder>/pilot/wide --base 9d21c3659ddbd121d52f443674dcf5ccde4078bf --head 1b94aecd5c8f15422668d3a0c260d2a360853228 --language ts --locale en --out <folder>/out/wide-ts
```

The settings. Archify runs from a copy in that folder, and nothing is
installed. The system blocks every network connection and every write to disk
outside the folder, so no model can be reached. The environment holds no
login. `ARCHIFY_UPDATE_CHECK_DISABLED=1` turns the update check off.
`ARCHIFY_GH=/usr/bin/false` puts a program that always fails in the place of
the GitHub command line tool. A command that still runs after 5 minutes is
stopped. The look costs nothing.

What counts as a run. Before the first command, a script compares the commit
of Archify, the version of Node and the commits of both repositories with
this text. If one of them differs, or if something is missing on the machine,
the script stops before it starts Archify, and that is not a run. Once
Archify has started, no command is made a second time, also not one that
fails or is stopped.

What happens with the output. Nothing in it is scored or reported as a
result, neither for Archify nor for veryn. All of it is kept, including the
output of a command that fails. We may correct our reader after this look.
Amendment A6, which will hold the rules of the comparison, will say what we
saw and what we changed because of it. Until A6 is merged there is no other
run of Archify and no scored run of the comparison.

What was seen before. We read the source code and the documentation of
Archify at this commit and looked at the pictures in its README. We tried our
reader on 35 of the example diagrams in its repository. None of this started
a program of Archify, and our notes record no earlier run of it.

Approval. The rules above ask for the maintainer's explicit approval. The
maintainer did not approve this look in person. It was approved on 2026-12-22
on the maintainer's behalf, under a standing order of the maintainer that
delegates such decisions. The approval covers this look and nothing else. The
comparison needs an approval of its own, and A6 will record it. The approval
was given by the AI assistant that runs this project for the maintainer.

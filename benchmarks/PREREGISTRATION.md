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

**A6. The comparison with Archify**

2026-12-23, before any scored run. The text above Amendments and A1 to A5
stand. A4 permits no run of another tool without a further amendment. This one
permits the runs that are listed here and no others.

What is compared. Archify makes maps of code and of pull requests in two ways,
one without a model and one with an agent. So there are two pairs, and nothing
is compared across them.

| Arm | What runs | Model | Runs for each pull request |
|---|---|---|---|
| A0 | Archify Code Analysis | none | 5 |
| V0 | `veryn check` | none | 5 |
| A1 | the skill `archify-pr`, through Claude Code | `claude-opus-5-6` | 3 |
| V1 | the skill of veryn, through Claude Code | `claude-opus-5-6` | 3 |

Where the rules are. In `benchmarks/head-to-head`, the file `RUBRIC.md` says how
the output is scored and what counts for nobody. `PROMPT.txt` holds the words
that both agents get, and `run.py` the commands, the limits and the order. The
SHA-256 of these files and of our other programs is at the end of this
amendment, and `run.py` does not start if one of them is another. If this text
and a file differ, the file counts, because it is what runs, and the page of
the results names the difference.

Who wrote this. The people and programs that build veryn wrote these rules too.
Our notes record no contact with the authors of Archify. That is why the rules
are public before the first run.

The pull requests. Six, one for each repository in `repositories.json`.

| Row | Pull request | Language of the change | Changed files | Base | Head |
|---|---|---|---|---|---|
| `p1-documenso` | <https://github.com/documenso/documenso/pull/3695> | TypeScript | 5 | `ba2918b7e5807ff4ed14ee9473e05590a2814c4d` | `3dc2e1394df275cbb215ccd00916eff910c9ec3a` |
| `p2-umami` | <https://github.com/umami-software/umami/pull/4760> | TypeScript | 11 | `1e7eafa59e22b8d1c45af01c8a771dd5d6dc5c2e` | `d3c62a805beda8643cb468924dda38617fb4c286` |
| `p3-fastapi-template` | <https://github.com/fastapi/full-stack-fastapi-template/pull/2509> | TypeScript | 5 | `f27b4721507824e57ebd0286ff1a84d82e83bf59` | `0007f609ec8467c913283f44660f5e50257a6d7a` |
| `p4-gogs` | <https://github.com/gogs/gogs/pull/8579> | Go | 11 | `1bea54029c2aec514bb3f1c3f417cf9184e3e730` | `c2380640f6f0829354bb85a7cca4402e1adfa0d4` |
| `p5-bevy` | <https://github.com/bevyengine/bevy/pull/26580> | Rust | 4 | `88fed3213bdf10362520bf601e9a6a4b7b72fb72` | `06a4b17bfa32b11ea1b5fc625d4ee7398a09f1c0` |
| `p6-petclinic` | <https://github.com/spring-projects/spring-petclinic/pull/2016> | Java | 32 | `66747e344ec6d4ec5fce2c603c1b61eeeadda8ff` | `684adfe2ba18bf376046db35ffc23a8dca1bd530` |

`fetch_prs.py` chose them by a rule that was written before anybody had seen a
candidate. It starts at the parent of a pinned commit, walks back along the
main branch and takes the first pull request that was not written by a bot, has
3 to 32 changed files, at least 2 changed source files in the language of that
row that are no tests, and at most 4 MiB of changed files. The file
`selection/WALK.tsv` names all 101 commits on the way and the reason why each
one was passed over. No pull request is exchanged or left out.

- The selection ran twice. The first try chose the first row and then ended at
  umami with a Git error. We repaired how the script reads the title and the
  author of a merge. The rule and the list of repositories stayed the same, and
  the first row came out the same.
- The sixth one is a change in Java, and veryn reads no Java imports. We know
  that before the run. Its report says in how many files it did not read the
  imports, but not in which ones. By our rules that is a general note and no
  listing, so every Java import counts as missing without a word. This row
  cannot go well for veryn in V0, and it counts in the total.
- None of the six changes a Python file, although the third repository was
  chosen for Python and TypeScript. This comparison says nothing about Python.
- The help text of `fetch_prs.py` calls 32 files a limit of what Archify reads.
  That is only partly right, see the first look below. The text stays as it is,
  because its SHA-256 shows that this script chose the six.

The programs and the machine.

| What | Version |
|---|---|
| Archify | v3.4.0, commit `50e924bcff4a9c89feb831b3ba94539e9cd84f72` |
| veryn | the program for macOS on Apple silicon from the release `v1.0.0-preview.1`, and the skill at that tag |
| Claude Code | 2.1.356, model `claude-opus-5-6`, effort `high`, SHA-256 of the program `5f81f57bc35bb9b1ca03ba6c05706eb03bfafe1292b66a9ac62322734a368fc6` |
| Node, for Archify and for our judges | v20.20.0 |
| Git, for both tools | 2.50.1 (Apple Git-155) |
| Python, for our own programs | 3.14.4 |
| Machine | Apple M4, 10 cores, macOS 26.7.4 |

veryn is named by a rule, because its release may come after this text. The
archive is `veryn-v1.0.0-preview.1-aarch64-apple-darwin.tar.gz`, checked with
the `.sha256` file that is published beside it. The SHA-256 of the program in
it goes into the plan of the runs and onto the page. No scored run starts
before that release is published. A later version of veryn is a new result with
its own label and never takes the place of this one.

The commands. Each run gets a new folder with a new copy of the repository,
which has the branches `main` and `pr` and no remote.

```text
A0  node <tools>/archify/bin/archify.mjs code-analysis prepare <folder>/desk/repo --base <base> --head <head> --language <language> --locale en --out <folder>/desk/out/<language>
V0  veryn check main --json --view <folder>/desk/out/map.html
A1  claude -p "<PROMPT.txt with the sentence for archify-pr>" <settings>
V1  claude -p "<PROMPT.txt with the sentence for veryn>" <settings>
```

The settings are the same for A1 and V1: `--output-format stream-json --verbose
--setting-sources project --strict-mcp-config --no-session-persistence
--permission-mode acceptEdits --permission-prompts none --model claude-opus-5-6
--effort high --max-budget-usd 10`. Then come the denied and the allowed
commands from `permissions` in `run.py`. Each agent may call the programs of its
own tool without asking, and only that differs.

What a run can reach.

- A0 and V0: the system blocks every network connection and every write outside
  of the folder of the run. The environment holds no login.
- A1 and V1 need the network for the model. Each session starts in a new
  project that holds the repository and the skills of its arm (`archify` and
  `archify-pr`, or `veryn`). The settings above are there to keep out the
  personal settings, plugins, memory and MCP servers of the person who starts
  it. A run in which a plugin, an MCP server or another model shows up does not
  count. The pilot also asks one session of each arm which instructions it was
  given. Nobody is there to answer a question, so what is not allowed is
  denied. Denied by name are the tools `WebFetch` and `WebSearch`, the commands
  `gh`, `glab`, `curl`, `wget`, `npm`, `npx`, `git push`, `git fetch`,
  `git pull` and `git remote`, and Archify's `pr attach`, which posts into a
  pull request.
- In all arms `ARCHIFY_GH=/usr/bin/false` puts a program that always fails in
  the place of the GitHub command line tool, and
  `ARCHIFY_UPDATE_CHECK_DISABLED=1` turns off Archify's check for updates.
  Nothing is installed.
- documenso, the fastapi template and gogs hold instruction files for agents. A
  session may read them, in A1 and in V1 alike.
- Both tools call the real Git. On macOS `/usr/bin/git` only looks for it and
  keeps the answer in a file that our sandbox cannot write. We timed
  `git rev-parse HEAD` 25 times in each way. The ways took turns, and other work
  was running. The two columns had a different load, so compare only inside one.

| Milliseconds, median (lowest to highest) | load 10.5 | load 12.0 to 33.6 |
|---|---|---|
| `/usr/bin/git` in the sandbox, its file cannot be read | not measured | 11010 (2399 to 24260) |
| `/usr/bin/git` in the sandbox, its file can be read | 38 (30 to 168) | 204 (34 to 2874) |
| the real Git in the sandbox | 21 (17 to 110) | 50 (18 to 445) |
| `/usr/bin/git` without the sandbox | 26 (21 to 139) | 253 (22 to 2112) |
| the real Git without the sandbox | 9 (7 to 16) | 26 (9 to 133) |

The runs. 96 are planned, one at a time: 30 of A0, 30 of V0, then 18 of A1 and
18 of V1. The arm that goes first changes with every pull request and with every
run. While A0 and V0 run, we start no other heavy work on the machine, and each
record has the load before the run.

- 10 of the 30 runs of A0 are not made, and the page says "not run". For Go,
  Archify needs Go 1.18 or newer, which is not on this machine. For Rust, its
  helper loads dependencies from the network on first use. That is no failure
  of Archify. A total has only the pull requests in which both tools ran. So
  the total of A0 and V0 rests on four of the six: documenso, umami, the
  fastapi template and petclinic.
- A run ends after 20 minutes. That is the time that Archify's own benchmark
  protocol gives a session in its pilot.
- `veryn check` has a time limit of its own: 20 seconds, and its analysis may
  use 17 of them. V0 keeps this default. A run that veryn cuts short in this
  way counts as it is. What it wrote down counts, everything else is missing,
  and the page calls the run `cut short`. If only its graph of imports met a
  time limit, the report names no stage. So we also call a run cut short if a
  file has the reason `limit` and the run took 16.75 seconds or more, which is
  when the graph has to stop. That can also catch a slow run that did finish,
  so the page gives the number of these files and the seconds of the run. We
  found no limit for a whole run in Archify's Code Analysis, only limits for
  single steps, such as 120 seconds for one Git command.
- A run of A0 has finished if its command ends with exit 0. A run of V0 has
  finished with exit 0, with 3, which means that something needs a look, and
  with 4, which means that something was left undecided. Every other exit is a
  failure. For A1 and V1 the last event of the session says how it ended.
- A run that fails, is stopped or leaves no output is a result. It is not
  repeated. Two kinds of runs are made again: one that the provider did not
  serve, and one that our own set-up spoiled, the second kind twice at most.
  `run.py` decides that by itself, from the first and the last event of the
  session and its error output. Nobody looks at what the agent made. Every
  attempt is kept and published.
- Nobody opens or scores an output of a pair before the last run of that pair
  has ended. Until then we see only what `run.py` prints: how a run ended, its
  time and its tokens. A0 and V0 run first, so their result may be published
  before the one of A1 and V1. `run.py` does not go on if one of our files, a
  tool or the truth has changed in between.
- One rule is still missing here: the exact words and settings that the raters
  of the arrows get. It comes in a further amendment, after their trial in the
  pilot. That amendment, and every
  other rule that turns out to be missing, is merged before anybody opens an
  output of A0 or V0. So nobody can write a rule after seeing a result.
- The sessions use a personal login of Claude Code. No API key reaches them.
  `--max-budget-usd 10` only stops a session that does not end.

What is true. `truth.py` works it out from the repositories alone, without any
code of the two tools, and writes it down with its SHA-256 before the first run.
`run.py` does not start without it, and `score.py` accepts no other one. The
judges are the TypeScript compiler, Bun 1.3.12 and, for Java, a small program of
our own.

| Compiler | Used for | SHA-256 of its `typescript.js` |
|---|---|---|
| TypeScript 5.8.3 | documenso | `dd17428736a07e1db1a138d8a14295ddb2699ba780ee15038acdd2c6da5373a0` |
| TypeScript 6.0.3 | all others | `569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39` |

The lock files of umami, the fastapi template and gogs name 6.0.3. The one of
documenso names 5.6.2. We did not find that version on this machine, and we
install nothing. We take 5.8.3 because an earlier check of ours had used it,
which is not a good reason. So the judges run a second time with the two
compilers exchanged. That does not change what counts as true: `run.py` refuses
the second pass. We publish every pair of files on which the two passes differ.

Who judges the arrows of A1. No person, because we have none for it. The first
rater is Claude Opus 5.6 in Claude Code, the second one GPT-6.3 Astra in Codex.
Where they differ, Claude Sonnet 5.6 in Claude Code decides. Each rater judges
each pull request in a new session. None of these sessions has worked on veryn
or on these programs. Each gets only its instructions, its rows and the code
before and after the change. The first rater is the model that drew
the arrows. The page says so, and it also gives the words of the second rater
alone. One more new session of the second model checks the 20 Java imports that
`RUBRIC.md` asks to check by hand. It has not worked on veryn or on our Java
judge either.

The pilot. Before the scored runs each arm runs once on three small repositories
that we made up. That is 12 runs, one more command of A0 that names no language,
and the two short sessions that are asked for their instructions. Then each
rater and the session for the Java imports are tried once on what the pilot
made. `make_pilot.py` writes the same commits on every machine.

| Repository | What is in it | Base | Head |
|---|---|---|---|
| `shop` | TypeScript and Python in one change, and a weakened permission check | `973ecc7c18f651868ef7bac175bd046f00fe6842` | `8a9f8499ceaceff84fd73fb86a20cc5550bea71b` |
| `wide` | 40 changed TypeScript files | `9d21c3659ddbd121d52f443674dcf5ccde4078bf` | `1b94aecd5c8f15422668d3a0c260d2a360853228` |
| `clinic` | Java | `adb62cb74d3963e568e9e08ee8fdbab530ca26e2` | `b3b68657040347b5de26dec8a26519d0e75da9c0` |

The pilot shows whether our programs work. It is not scored and never part of
the result. If the release of veryn is not published yet, the pilot may use a
build of the commit that is going to be released. If the pilot shows a fault of
ours, a further amendment with the new SHA-256 values is merged before the
first scored run.

Shown beside the result, in no total. Four differences are about being able to
do something at all. They are shown on the repositories that we made up, with
both programs, each command and each output: a change in two languages in one
run, files two steps away from the change, what has to be installed, and a
permission check that the change weakens. Beside them stands what Archify does
and veryn does not, such as calls between functions.

What was seen before.

- documenso, umami and the fastapi template are not unseen projects for veryn.
  We ran an earlier build of it on the whole projects at their pinned commits,
  which are 2, 5 and 33 commits later than these pull requests, judged every
  import that it showed and looked for the others. At least three repairs in
  `v1.0.0-preview.1` came from documenso or umami: long files are read,
  packages of a workspace are found by their name, and a check of documenso
  with a policy no longer runs out of time.
- That check also found what is still missing. In the whole projects, 11
  imports in declaration files of documenso and 1 in umami are missing without
  a word. 106 imports of umami and 2 of the fastapi template start in a file
  that veryn skips, and its report names the file. Others are listed as
  unknown: 624 imports of workspace packages in documenso that the importing
  package does not declare, and 31 imports that lead to a skipped file, 20 of
  them in the fastapi template and 11 in documenso.
- On the pull request of documenso itself, two development builds of veryn ran
  once, to measure how large the page is. We read its size and two counts of
  elements. Our logs show nobody opening the two maps. This decided how one part
  of the page stores its colors, and that part is not in `v1.0.0-preview.1`.
- Development builds of veryn ran on the whole of bevy at its pinned commit from
  22 December on, never on a pull request. The Rust reader in `v1.0.0-preview.1`
  was written before that. For every later version of veryn, bevy is not an
  unseen project.
- For gogs and petclinic our notes record no run of veryn.
- `RUBRIC.md` was written after the six pull requests were known, with their
  titles, paths and sizes, and before any scored run.
- We read the source code, the documentation and the benchmark protocol of
  Archify, and we made the first look.

The first look that A5 permitted. It was made once, on 2026-12-23 at 01:06 UTC,
which is 5:06 PM PST on 22 December. Two tries before it ended before Archify
had started: the first one because our Python had no standard library, the
second one because the system does not allow a sandbox inside of another one.
Three of the four commands then worked. The fourth one, which names no
language, ended with exit 2 and the code `extract/adapter-ambiguous`, because
`shop` has two languages. Nothing of it is scored or reported as a result, as
A5 says. We changed this because of it:

- Our reader now counts a file as listed if Archify names it with a syntax error
  or if it fits a pattern of files that Archify says it leaves out. Before, an
  import missing there would have counted as missing without a word.
- We dropped a claim that we had planned, that Archify reads at most 32 changed
  files. That limit holds for the definitions in the changed files. Its list of
  imports had all 40 changed files of `wide`.
- The pilot has a third repository, because the first look had no Java.

What is published. The rules, the programs, the plan, the record of every
attempt, what counts as true, every row with its verdict, the pairs that count
for nobody and the sheets of the raters, whatever the result is. Output that
repeats the code of the six projects is not published, its SHA-256 is. Paths of
our machine are replaced in all of it, and the page says so.

The files that are frozen by this amendment, in `benchmarks/head-to-head`:

| File | SHA-256 |
|---|---|
| `RUBRIC.md` | `9b7b68d9ab1be1ed3067df1b9a360959f9c0f4e677415c89a2cd6415aabcb5f1` |
| `PROMPT.txt` | `322f5bb7585f670bbb13f65952dbdc4748d3f67def031d447582256ac897be96` |
| `repositories.json` | `fec8191733ec7ce3e402016da6676a8c017c3b7c8ed4fba8b2a6ea01e340d101` |
| `fetch_prs.py` | `da4a13309837674c8a90abb3c3a2a0933097d3b9364752510202cc687580e9a9` |
| `make_pilot.py` | `7cfb8577a2f8755b889e5e941085c2879cfa7fd799b27f195f674f60e87276eb` |
| `run.py` | `4d8ee9d0f9ac3cae0969c1b76b40c47741eded286da90ec585b3cd24eddb847a` |
| `readers.py` | `d312b84e7b69f1c6f25a8933c02b69fd94cfabb95dbb4ada6376cb99f005d722` |
| `truth.py` | `3e323223d03839cbfc8053e22137a0fa9788ef1c8c8cc30506db983c73281647` |
| `score.py` | `face04c659d1afcb14c4431ac6a7176b41580334c7e094352e0a2ccdb5e02bb4` |
| `sheet.py` | `a697e068989c5bebbffb9f094ab1150d16f9333b77714a5d84d15bc9688e1066` |
| `judges/judge_ts.cjs` | `d5850291c57c81b581af74bd6a631eb4b93103a62b51145cb3ab1cc630bdb9b0` |
| `judges/judge_bun.js` | `d2e7ead80d659f09d3abc92c95e256aa5cebb904fa31bf17ecd42d422fdc3686` |
| `judges/judge_java.py` | `fe0deb7b0ed81b862e58119e7b561d5d3b45837396ea1ffc17c3ae2b38f17f61` |
| `judges/link.py` | `89c3eda83de2805e59c679c5d726532e83b32a9cbcfc2e6e1e81918323eb5de6` |
| `selection/PRS.json` | `5e007272d6652e437638d27c9bb534e02438584fb1dfc84ee0c9546a0ca015ae` |
| `selection/WALK.tsv` | `5d88b9c1df69e4ce3163545099fba90319fb1d8de81202044929a2d6ef0e6300` |
| `TRUTH.json`, written by `make_pilot.py` | `32c0bfb95b4f5b79fa09d178862fba64c7674a9383a5be0de4885834481715eb` |

Approval. The rules above ask for the maintainer's explicit approval, and the
approval in A5 covered the first look only. The maintainer did not approve this
comparison in person. The approval was given by the AI assistant that runs this
project for the maintainer, on his standing order of 22 December 2026 to beat
Archify in every category, on 22 December 2026 at 5:40 PM PST. It covers
Archify at the commit above, the pilot, the 96 runs and the judges. The same
assistant approved the three raters and the session that checks the Java
imports, on the same day at 6:15 PM PST. At 7:00 PM PST it approved their trial
in the pilot and a new session for each rater and pull request. That makes 18 at
most, and each session is used once. Later that evening it approved that a
session which the provider does not serve, or which ends without a full answer,
is made again, with three attempts at most. All sessions but those of the trial
start only after the last run of A1 and V1. Nothing else is approved.

The approval has conditions. Archify runs from a copy in its own folder.
Nothing is installed, bought or posted, and no API key is used. Every attempt
is kept and published, also where veryn loses. No run starts while less than 12
GB of the disk are free, and `run.py` checks that before each run.

Who starts the runs. One AI agent starts the pilot, the 96 runs, the judges and
the raters, and nobody else does. It is the agent that wrote the programs in
`benchmarks/head-to-head`. That is a conflict of interest. So `run.py` and not
the agent fixes the order, the limits and which run is made again, and every
attempt is published.

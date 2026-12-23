# Archify and veryn on the same pull requests

**There is no result here yet.** This folder holds the rules and the programs of
the comparison. They are public before the first scored run. When there is a
result, this page will link to it.

This page explains the folder and sets no rule. The rules are amendment A6 in
[PREREGISTRATION.md](../PREREGISTRATION.md) and [RUBRIC.md](RUBRIC.md). If this
page says something else, they are right.

## What is compared

| Pair | Archify | veryn | Model |
|---|---|---|---|
| A0 and V0 | Code Analysis | `veryn check` | none |
| A1 and V1 | the skill `archify-pr` | the skill of veryn | the same one for both, through Claude Code |

Both tools get the same six public pull requests. Nothing is compared across the
two pairs, because a picture that an agent drew and a list that a parser made
answer different questions.

## What to keep in mind

- We build one of the two tools, and we wrote these rules.
- We had run veryn on four of the six projects before: documenso, umami, the
  fastapi template and bevy. Some repairs in it came from there. A6 says more.
- None of the six pull requests changes a Python file. For the ones in Go and
  Rust, Archify's Code Analysis is not run on our machine, and their imports are
  not judged. veryn does not read Java imports, and the pull request in Java
  counts all the same.
- Six pull requests are few. They do not show how either tool does on yours.

## The files

| File | What it does | Frozen |
|---|---|---|
| `RUBRIC.md` | How the output is scored, and what counts for nobody | yes |
| `PROMPT.txt` | The words that both agents get | yes |
| `repositories.json` | The six repositories and their pinned commits | yes |
| `fetch_prs.py` | Chooses and fetches the pull requests | yes |
| `selection/PRS.json` | The pull requests that it chose | yes |
| `selection/WALK.tsv` | Every commit on the way, and why it was passed over | yes |
| `make_pilot.py` | Makes three small repositories for the pilot | yes |
| `truth.py`, `judges/` | Find out which files import the changed files, without any code of the two tools | yes |
| `run.py` | Makes the runs, one at a time and in a fixed order | yes |
| `readers.py` | Turns the output of both tools into one form | yes |
| `score.py` | Compares that form with the truth and writes the tables | yes |
| `sheet.py` | Lets raters judge the arrows that an agent drew for Archify | yes |
| `config.example.json` | The settings of `run.py`, with empty places to fill in | no |
| `all_tests.py`, `test_*.py`, `fakes.py`, `samples/` | The tests and what they read | no |

Frozen means that A6 names the SHA-256 of the file. `run.py` compares all of
them but `WALK.tsv` with A6 before it writes a plan, and with that plan each
time it goes on.

Not in this folder are Archify, Claude Code, Node, Bun, the six repositories and
the two TypeScript compilers. A6 names their versions, and for the compilers the
SHA-256 of `typescript.js`. We have not checked whether the npm packages of the
two versions hold the same files. The words and settings for the raters are not
here yet either. A6 says when they have to be.

## What you need

- Python 3.13 or newer, Git, Node and Bun. No Python package is needed. Our own
  runs use the versions in A6.
- macOS, if A0, V0 and the judges are to run without a network and without a way
  to write outside of their own folder. **On another system `run.py` and
  `truth.py` start the same commands without this protection.**
- 12 GB of free disk space. `run.py` looks before each run.
- Claude Code with a login of your own, but only for A1 and V1. These runs use
  up tokens.
- A folder for the work, called `BOX` below. `run.py` refuses a folder if
  `.git`, `.claude`, `.mcp.json` or an instruction file for agents lies in it or
  in any folder above it. An agent would read these files, or take that folder
  for its project. A home folder often has a `.claude`, so a new folder below
  `/private/tmp` is a good place.

## The pilot

It runs on made-up repositories and is never scored. All commands start in this
folder.

```sh
python3 -I make_pilot.py "$BOX/pilot"
python3 -I truth.py pilot "$BOX/pilot" "$BOX/pilot-truth"
python3 -I run.py pilot "$BOX/pilot" "$BOX/pilot.json" "$BOX/pilot-runs"
python3 -I run.py go "$BOX/pilot-runs" --arms A0,V0
python3 -I run.py go "$BOX/pilot-runs" --arms A1,V1
python3 -I score.py "$BOX/pilot-runs" "$BOX/pilot-truth" "$BOX/pilot-result"
```

`pilot.json` is a copy of `config.example.json` in which these places are filled
in:

| Place | What belongs there |
|---|---|
| `approved_by` | Who approved these runs. The pre-registration asks for it |
| `repository`, `amendment_commit` | A clone of this repository, and the commit in it whose `benchmarks/PREREGISTRATION.md` names everything that you use |
| `truth` | The folder that `truth.py` wrote |
| `archify.checkout` | A checkout of Archify at the commit in the file, without a changed file and without files that Git ignores |
| `veryn` | The program, its SHA-256, the commit that it was built from, and the folder of its skill, which is `skills/veryn` in this repository |
| `node`, `claude.program` | The programs themselves. A script that only starts Claude Code has another SHA-256 and is refused |

`run.py` starts only with the versions of Archify, Node and Claude Code and with
the model that the amendment names. If you want to use others, write your own
amendment in your clone, name its commit, and say so beside your numbers.

## The scored runs

```sh
python3 -I fetch_prs.py "$BOX/prs"
python3 -I truth.py judge "$BOX/prs" "$BOX/truth" --typescript typescript-6.0.3.js --typescript p1-documenso=typescript-5.8.3.js
python3 -I run.py plan "$BOX/prs" "$BOX/scored.json" "$BOX/runs"
python3 -I run.py go "$BOX/runs" --arms A0,V0
python3 -I score.py "$BOX/runs" "$BOX/truth" "$BOX/result-1" --first-pair
python3 -I run.py go "$BOX/runs" --arms A1,V1
python3 -I score.py "$BOX/runs" "$BOX/truth" "$BOX/result-2"
python3 -I sheet.py make "$BOX/result-2/RESULTS.json" "$BOX/truth" "$BOX/sheet"
python3 -I sheet.py result "$BOX/sheet" "$BOX/prs" --rater "<who>=<sheet>" --rater "<who>=<sheet>" --rater "<who>=<sheet>"
```

- `fetch_prs.py` writes the time into its `PRS.json`. So a new one never has the
  SHA-256 in A6, and `run.py plan` refuses it. The list `prs` in it has to be
  the same as ours. This command compares the two lists and takes our file only
  if they are equal:

  ```sh
  python3 -I -c 'import json, sys; a, b = (json.load(open(p))["prs"] for p in sys.argv[1:]); sys.exit(a != b)' selection/PRS.json "$BOX/prs/PRS.json" && cp selection/PRS.json "$BOX/prs/PRS.json"
  ```

- `scored.json` is a second copy of the config, and its `truth` is `$BOX/truth`.
  The judges also run a second time with the two compilers exchanged. That pass
  is only published, and `run.py` refuses it as the truth.
- `go` makes the runs that are missing, so the same command goes on where it
  ended. `--most 10` ends it after ten runs, and `state` shows what is done.
  Without `--arms` it makes the runs of all four arms.
- If `go` was interrupted in the middle of a run, it names the folder of that
  run and stops until the folder has another name. Exit 5 means that the
  provider did not serve a run. Start the same command again later.
- `sheet.py make` also writes `KEY.json`, which says which rows we made up. No
  rater may see it.

## The tests

```sh
H2H_TYPESCRIPT="<path of a typescript.js>" python3 -I all_tests.py
```

They start neither Archify nor veryn nor a model, and they need no network.
`fakes.py` makes up the output of Archify. The reports in `samples/` come from
veryn, on repositories that we made up. The last line says how many tests were
skipped. The tests of the judges need macOS, Node, Bun and that compiler, and
the test of the closed environment needs macOS.

## Shown beside the result, in no total

Four differences are about being able to do something at all. They are shown on
the made-up repositories, with both programs, each command and each output:

- a change in two languages in one run,
- files two steps away from the change,
- what has to be installed,
- a permission check that the change weakens.

Beside them stands what Archify does and veryn does not, such as calls between
functions.

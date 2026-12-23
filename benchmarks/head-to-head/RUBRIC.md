# How the runs are scored

Written before any scored run, but after the six pull requests were known. It is frozen, with its SHA-256, by the amendment of `benchmarks/PREREGISTRATION.md` that permits the runs. That amendment also says what the first unscored look at Archify's output changed in it.

## Who is compared with whom
- **A0 with V0**: Archify Code Analysis alone and veryn alone. **Both read the imports with a parser, and neither uses a model.** So this pair compares two tools of the same kind, and nobody should conclude from it that only one of them reads the code.
- **A1 with V1**: the skill `archify-pr` and the skill of veryn, both through Claude Code with the same model, the same prompt but for one sentence, and the same limits.
- Never across the pairs. A picture that an agent drew and a list that a parser made answer different questions.

## Which rows count
All six pull requests were chosen by a rule that was fixed before anybody saw them. None is exchanged, and none is left out because a tool does badly on it. Five are in languages whose imports veryn reads. Java is not one of them, and that row counts.

A tool that cannot run on our machine for a reason of the machine (Archify needs Go for Go, and its Rust helper may load dependencies from a network that these runs do not have) is **not run**, with the reason. That is no failure of the tool. A total covers only the rows in which both tools of the pair ran. The other rows are shown one by one and in no total.

## How a run can end
- `failed`, `timeout`, `budget` and `no output` are results of the tool. Such a run is shown, is not repeated, and found nothing.
- `cut short` means that veryn stopped its own work. `veryn check` has a time limit of 20 seconds, and its analysis may use 17 of them. We keep this default. Such a run is a result too and is not repeated: what it wrote down counts, everything else is missing, and its time is not among the times of the runs that ended with `ok`. If only its graph of imports met a time limit, the report names no stage. So a run is called cut short, too, if a file has the reason `limit` and the run took 16.75 seconds or more, which is when the graph has to stop. By the source code of veryn this finds every such run. It can also catch a slow run that did finish, so the page gives the number of these files and the seconds of the run. We found no limit for a whole run in Archify's Code Analysis, only limits for single steps, such as 120 seconds for one Git command.
- `unreadable` means that our reader does not understand the output. That is our fault until somebody shows that it is not. We correct the reader, publish the difference, and read the output that was kept. The run is not repeated.
- `refused` (the provider did not serve us) and `void` (our own set-up was wrong) are not results. They are published too.

## Imports that lead into the change (A0, V0)
The unit is one side (before or after), one importing file and one changed file. Everything else that a tool prints is left out here and shown further below.

### Where the truth comes from
It is computed from the repositories alone, by programs that are frozen like the rest, and it is written down with its SHA-256 before anybody reads an output. No code of either tool is in it.

| Language | What decides |
|---|---|
| TypeScript, JavaScript | The TypeScript compiler finds the import statements. Where each of them leads is asked twice, once the compiler and once Bun, and both have to name the same file. Bun does not look for statements of its own, so **whether an import exists rests on the compiler alone, and Archify uses the same parser**. Bun never loads a declaration file (`.d.ts`), so for these the compiler decides alone |
| Java | A small program of our own reads `package` and `import` and looks for the file that declares the type. It is one judge and we wrote it, because this machine has no Java. Every row where a tool and this judge differ is published with its line of code. Of the imports that it finds, 20 are checked by hand. `truth.py sample` picks them with the seed 20261224, which is written down here before the run, and we say who checked them, a person or a model |
| Python | No judge. None of the six pull requests changes a Python file |
| Go, Rust | No judge on this machine. Archify is not run there either, so these rows are in no total. We write "not judged" and not a number |

**Not judged** are a pair on which the two judges differ and a file that has a syntax error or that no judge reads. Such a pair counts for nobody and against nobody. Every table with a total shows their number in the same row, so that a reader sees at once how much this rule leaves out. Each one is published with the answers of both judges and of both tools, so that everybody can see whether this rule hides something. We know that veryn does not follow some imports of and in declaration files. These rows are judged, and they count.

### The words
| Word | Meaning |
|---|---|
| right | the import exists, and the line shown lies inside of a statement that makes it |
| right, no line | the import exists, and the tool shows no line for that side |
| wrong line | the import exists, but not at the line shown |
| wrong | a judge read the file without a syntax error, and it does not import the changed file |
| missing, listed | the import exists, the tool does not show it, but it names that line as unknown, or it names that file as not read or not read completely, by its path or by a pattern of file names that it prints |
| missing, silent | the import exists, and the tool says nothing about that line or that file. A general note that something may be missing is no listing, for neither tool |
| beside | the file depends on the changed file, but not through an import statement. It is no mistake to show it and no miss to leave it out. The number is shown for both tools |

**Beside** are: a package file that Python runs on the way; a type of the same package in Java, which needs no import statement and which Archify shows; a Java import of a whole package (`import a.b.*`), which names no file; a mock, `require.resolve`, `new URL` and a reference comment in TypeScript.

An unresolved import in Archify's facts can be an outside package or a gap. The facts do not say which for the single line, so each one counts as "listed". That favors Archify.

## Shown beside, not scored
Files two steps away that the tool names, the rows of the word "beside", **function calls into the change, which Archify reads and veryn does not**, types of diagrams, pictures, videos, and permission checks, which veryn compares and in which we found nothing similar in Archify. No number of this list goes into a total.

## Arrows that an agent drew (A1)
An arrow can mean an import, a call, a flow of data or an order in time. So "there is no such import" does not make it wrong. Rated are all arrows of **the first run of each pull request that ended with `ok`**. That is fixed here, before any run, so that nobody can choose. Two raters judge each arrow alone, with the code of both sides at hand:

| Word | Meaning |
|---|---|
| supported | a line of the code shows what the arrow says. The rater writes down file and line |
| contradicted | the code shows that it is not so. The rater writes down file and line |
| cannot tell | neither of the two |

The sheet is shuffled. One row in ten is an arrow that we made up: it joins two boxes of a real picture between whose files the judges found no chain of imports in either direction. Its words and its sources come from a real arrow of the same picture. It shows whether the raters look at the code. Such a row can still be true for another reason, such as a request over the network, so we give the numbers and do not call every "supported" a mistake. The raters know that all other rows come from Archify: the sheet is **not blind**, and we say so. We say of each rater whether it is a person or a model. Agreement is given as Cohen's kappa, without the rows that we made up. A third rater decides where the two differ. The page gives the words of the second rater alone, too, so that everybody sees the result without the first one.

V1 saves a map of parsed imports. If it is the same file, byte for byte, as the map that V0 saved for the same pull request, its imports are the same and are not rated again. If it is another file, or if there is none, the page says so.

## For each run of all four arms
- **Files named.** Share of the changed files that the output names, and share of the files that import a changed file directly after the change, by the truth above. A0 and V0 name a file when it stands in their list of changed files or at one end of an import that they show. A1 and V1 name it when its path, or a file name that is unique in the repository, stands in the result that they saved. In Go and Rust the second share is "not judged".
- **The same on each run?** A0 and V0: the same set of rows. A1: two arrows are the same when they join boxes that cite the same files, whatever the words on them are. Arrows that occur in every run are divided by arrows that occur in any. An arrow at a box without a file cannot be compared in this way. We give the number of these arrows and do not count them as different.
- **Time** in seconds, as median, smallest and largest of the runs that ended with `ok`, always beside the number of runs that did not.
- **Tokens**, only A1 and V1, as median for each kind: read, written, read from the cache, written to the cache. A0 and V0 call no model. That is how they are built and no measurement.
- Everything but the rated arrows is computed for every run and given as median and range, not for a chosen one.

## What the page says
Every table has both tools side by side, also where veryn loses. An empty cell says "not run", "not rated" or "not judged" and why. All attempts are published, also those that did not count. The page draws no conclusion in words that a table does not show.

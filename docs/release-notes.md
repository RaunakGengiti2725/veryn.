# veryn. v1.0.0-preview.1, a public preview

Use veryn. to review whether a change removed a permission check. It reads source code and a policy you write. It runs on your computer and does not run your code. For example, you can ask whether a handler checks permission to edit a workspace before it updates the workspace in SQL.

## What this preview cannot prove

A guard of the kind `returns_checked` gives no proof in this preview. Calls behind such a guard are not reported as `EstablishedUnderModel`. Use one of the other guard kinds only if your guard really behaves that way.

A call behind a declared loader also gets no proof if the loader is given anything beside the key that is not a constant, as in `findProject(id, tenant)`.

Declare every call that loads a row as `[[loader]]`. On TypeScript, a check of a row whose load is declared as a pure `[[non_guard]]` gives no proof. The result is usually `Unknown`: `MayMutation` if the check is awaited, `UnboundResource` if it is not.

No proof survives a call of a function of the same file between the check and the write, and none is given if the check or the write stands in such a function. If the key is a parameter of the handler, a call of such a function before the check has the same effect.

If another declared guard runs between the check of a loaded row and the write, as in `admin(user, row)`, `login(user)`, `save(row)`, the answer is `Unknown` in TypeScript, TSX, JavaScript and Python. Put the check of the row last, directly before the write.

In TSX, JavaScript and Python, the answer is `Unknown` if a handler loads a row and then awaits the check, as in `const row = await find(id)`, `await admin(user, row)`, `save(row)`. A guard that needs no `await` avoids this.

A query for the user's own rows is proved only if no other call or query runs before it in the handler. Other code can change the user while the handler waits, so a user id that is first read after an `await` gives `Unknown`.

Known wrong results include missed calls, false alarms and incorrect conclusions that a check holds. Findings on real code are still often false alarms. Work on precision continues. Known limits and assumptions are listed in [docs/limits.md](https://github.com/RaunakGengiti2725/veryn./blob/v1.0.0-preview.1/docs/limits.md). Read them before relying on a result. Do not use it as the only review of a change, and do not let it approve one.

## What works

Start with TypeScript (`.ts`) and SQL for PostgreSQL or SQLite. Deep checks need a `policy.toml` file. Run `veryn init <dir>` to draft one. Review the proposals, replace each guard's `kind = "EDIT"` and save the result as `policy.toml`. See the [complete policy example](https://github.com/RaunakGengiti2725/veryn./blob/v1.0.0-preview.1/docs/policy.md#complete-example).

Run `veryn analyze <dir>` to read the report. In a Git repository, `veryn check` reviews your local changes in one step and says what it could not determine.

To compare two directories, run `veryn diff <base> <head>`.

TSX and JavaScript have limited support. Python is experimental. We have yet to prove a Python handler on real code. In 15 other languages, syntax matches for sensitive calls appear as `Unknown(UnsupportedLanguage)`.

## How to read a result

- `EstablishedUnderModel` means veryn. concluded that the requirement held under its model and policy assumptions. That conclusion can be wrong.
- `StaticCandidate` points to a possible missing check. Look for a check that the analysis missed.
- `Unknown` means veryn. could not decide. The report gives a cause. Unknown is never a pass.

A call can be missing from the report. An empty list of findings does not mean every call was checked.

## An assumption to check: declared loaders

When you declare a function as a `[[loader]]` in the policy, veryn. assumes that every call returns a new object. It does not check this. A loader that returns rows from a cache breaks the assumption.

```ts
await refreshOwner(id);        // another module changes the cached row
const row = await find(id);    // declared as a loader, returns the same cached object
requireOwner(user, row);       // checks the changed copy, not the stored row
await query("UPDATE items SET name = $1 WHERE id = $2", [name, row.id]);
```

veryn. can report this update as `EstablishedUnderModel` although the stored row belongs to someone else. Declare a function as a loader only if it reads the row again at every call.

## Where results can go wrong

veryn. trusts your policy. A wrong guard or owner column in the policy can lead to a wrong conclusion.

A framework hook can change the request or the user while a handler runs. The analysis does not fully cover these changes. A change to the caller or the checked row can make a check stale. Pay particular attention to shared objects, callbacks, code that runs while a handler waits, and functions that return or throw a reference to the same object. Check that the guard covers the right action, table and key. A policy can also point to a different module or owner column than intended.

Check that a permission still follows from the condition that granted it. Look for guards that receive a computed action, keys taken from a request instead of a loaded row, and loaders that return the same object twice. Review methods that change a row inside a shared object. In Python, check when a coroutine starts and whether an exception carries a row or a callback.

Follow calls through aliases and wrappers, including calls in the sink's own file. Check for a second table, a view or a database function behind a SQL statement. A framework check outside the handler can cause a false alarm. The [limits page](https://github.com/RaunakGengiti2725/veryn./blob/v1.0.0-preview.1/docs/limits.md) lists the cases and assumptions to review.

Review files and routes missing from the report. Use lowercase `.ts`, `.mts` or `.cts` for TypeScript. A file such as `b.TS` can leave a call out of the report and make the report incomplete. Check that the program can load the module, including any regular expressions.

There is no comparison with other tools yet. This preview is available from source and, when published, as GitHub release archives. It is not distributed through npm or Homebrew.

## Download

The binaries are unsigned. Choose the archive for your system. Linux requires glibc 2.34 or newer. On macOS, choose `aarch64` for Apple silicon and `x86_64` for Intel.

- Linux: `x86_64-unknown-linux-gnu` or `aarch64-unknown-linux-gnu`
- macOS: `aarch64-apple-darwin` or `x86_64-apple-darwin`

Download the archive and its `.sha256` file into the same empty directory. Replace `<archive>` with the full name of the archive and run `shasum -a 256 -c <archive>.sha256` on macOS or `sha256sum -c <archive>.sha256` on Linux. Continue only if the command prints `OK`. The checksum shows whether the download is damaged. It does not show who made the file.

macOS may block the first start, because the binary has no signature. [The install guide](https://github.com/RaunakGengiti2725/veryn./blob/v1.0.0-preview.1/docs/install.md) says what to do. There is no npm package yet.

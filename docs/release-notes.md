# veryn. v0.1.0, a preview

veryn. reads the source code of a project and a policy that you write. For each sensitive call that the policy names, such as an `UPDATE` on a table, it reports whether the check that the policy asks for comes first on every path. It runs on your computer and does not run your code.

This is a preview. The results can be wrong. Read [the known limitations](https://github.com/RaunakGengiti2725/veryn./blob/v0.1.0/docs/limits.md) before relying on a result. Do not use it as the only review of a change, and do not let it approve one.

## What the answers mean

- `EstablishedUnderModel`: under your policy and the model of veryn., every path to the call makes the required check first. It is a statement about the model and not about the running program. veryn. trusts what the policy says about your guards.
- `StaticCandidate`: veryn. found a path without the required check. Look at it. It is not a confirmed defect, because the program can have a check that veryn. does not see.
- `Unknown`: veryn. could not decide, and the report names the cause. Unknown is never a pass.

A call that the policy does not match has no answer at all. A missing line does not mean that the call was checked.

## What works today

- TypeScript files (`.ts`) with SQL for PostgreSQL or SQLite get answers today. Start there.
- A write of a loaded row can be proved only if the policy declares the function that loads it as a [`[[loader]]`](https://github.com/RaunakGengiti2725/veryn./blob/v0.1.0/docs/policy.md#loader), and if nothing but the check stands between the load and the write. A read of the caller's own rows is proved only if no call or query comes before it.
- TSX, JavaScript and Python are early. Most ordinary handlers in them are Unknown, because one form that veryn. does not read yet is enough. [The limits page](https://github.com/RaunakGengiti2725/veryn./blob/v0.1.0/docs/limits.md#unknown-causes) lists the forms, for example a template literal, an f-string or `return { ok: true }`.
- In 15 other languages veryn. only finds the calls that the policy names and reports them as Unknown.

You need a `policy.toml`. `veryn init` writes a draft for TypeScript projects, and every line of it needs your review.

## Download

The binaries are unsigned. Choose the archive for your system. Linux requires glibc. On macOS, choose `aarch64` for Apple silicon and `x86_64` for Intel.

- Linux: `x86_64-unknown-linux-gnu` or `aarch64-unknown-linux-gnu`
- macOS: `aarch64-apple-darwin` or `x86_64-apple-darwin`

Download the archive and its `.sha256` file into the same empty directory. Replace `<archive>` with the full name of the archive and run `shasum -a 256 -c <archive>.sha256` on macOS or `sha256sum -c <archive>.sha256` on Linux. Continue only if the command prints `OK`. The checksum shows whether the download is damaged. It does not show who made the file.

macOS may block the first start, because the binary has no signature. [The install guide](https://github.com/RaunakGengiti2725/veryn./blob/v0.1.0/docs/install.md) says what to do. There is no npm package yet.

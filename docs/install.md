# Build and run veryn offline

Start at the root of this checkout. You need its `Cargo.lock`, Rust 1.100.1
available through rustup, a native C/C++ toolchain and linker, and the locked
dependencies in Cargo's local cache. This builds from source without a registry
release. It does not bootstrap a new machine or enable hooks.

```sh
cargo +1.100.1 build --offline --locked -p veryn-cli --bin veryn
```

For a native debug build, Cargo puts the executable in `target/debug` or,
if you set `CARGO_TARGET_DIR`, in that directory's `debug` subdirectory.
These POSIX shell commands use the build directly. On Windows the executable
name is `veryn.exe`.

```sh
binary="${CARGO_TARGET_DIR:-target}/debug/veryn"
fixture="$PWD/fixtures/ts/cp01_workspace_family"
"$binary" analyze "$fixture" --format json --pretty --threads 1
"$binary" analyze "$fixture" --format summary --threads 2
```

Compare the `veryn.analysis/0` JSON with `expected.json` in the fixture.
The summary reports three obligations: one established under the model,
one static candidate and one unknown. Exit 0 means the command produced
a report, not that every obligation passed. Exit 64 means incorrect usage,
1 means a runtime error, and 2 is reserved.

To run a separate copy, choose a new empty directory, copy the executable
there with its execute permissions intact and set `binary` to the copy's
absolute path. Keep `fixture` pointed at the checkout. The lockfile pins
dependency versions, not identical binary bytes across hosts.

## Check prerequisites

If Cargo cannot find a package offline, check that its index entry and source
are cached for this checkout. If a native build fails, check the first compiler
or linker error and confirm the C and C++ compilers and platform SDK are
available. An offline build cannot fetch missing tools or dependencies.

With the minimum Rust toolchain already available, check all workspace targets:

```sh
cargo +1.98.0 check --workspace --all-targets --locked --offline
```

## Install with cargo

From the checkout root, run:

```sh
cargo +1.100.1 install --locked --path crates/veryn-cli
```

Cargo installs `veryn` in its bin directory (normally `$HOME/.cargo/bin`).
If that directory is on your `PATH`, you can run `veryn` from any directory.
Without network access, use the offline build instructions above.

Run `veryn --version` to check which version your shell finds.
Run `veryn --help` to list the commands.

For next steps, see [the guide index](README.md).

## Prebuilt binaries

The first release has not yet been published. Once it is available, open the
[releases page](https://github.com/RaunakGengiti2725/veryn./releases) and
choose the target for your system:

| System | Target |
| --- | --- |
| Linux with glibc, Intel or AMD 64-bit | `x86_64-unknown-linux-gnu` |
| Linux with glibc, ARM64 | `aarch64-unknown-linux-gnu` |
| macOS, Apple silicon | `aarch64-apple-darwin` |
| macOS, Intel | `x86_64-apple-darwin` |

Download `veryn-<tag>-<target>.tar.gz` and its matching `.sha256` file
into an empty directory. In that directory, set `archive` to the actual
filename and run the checksum command for your system:

```sh
archive='veryn-<tag>-<target>.tar.gz'
shasum -a 256 -c "$archive.sha256"  # macOS
sha256sum -c "$archive.sha256"      # Linux
```

Continue only if the command reports `OK`. The checksum checks the download
for corruption. It does not authenticate the publisher.

Extract the archive, then replace `/path/to/project` with your project directory:

```sh
tar -xzf "$archive"
./veryn analyze /path/to/project --format summary
```

The binary has no code signature. If macOS quarantines it, confirm that you
trust the source and that the checksum matched. After the blocked launch,
open System Settings > Privacy & Security, choose Open Anyway for `veryn`,
and run the analysis command again.

## Add the review skill to a project

Install the `veryn` executable first and check that `veryn --version` works
in the shell your agent uses. The skill gives your agent review instructions.
It does not install the executable or enable hooks.

We have not tested this command against the public repository yet.
Run it from the project you want to review with Node.js and npm available.
The period after `veryn` is part of the repository name.

```sh
npx skills add "RaunakGengiti2725/veryn./skills/veryn" --skill veryn
```

Choose your agent and project scope when prompted. The installer uses the
network to fetch the skill. The `skills/veryn` path selects just the folder
containing `SKILL.md`. Review the files it adds before committing them.

Ask your agent to use the veryn skill to review your changes. The local
check reads the code without sending it to a model. Your agent can still
share the report with its model, so review your agent's privacy settings.

## Supply chain

CI runs `cargo-deny` daily and on changes to dependency manifests, the lockfile,
the policy or its workflow. It checks licenses, dependency bans and sources.
The separate advisory check is optional for merges because new advisories can
affect dependencies even when the lockfile stays the same.

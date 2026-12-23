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
choose the target for your system. Linux requires glibc 2.34 or newer.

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

## Install in a Git project

Once the preview is public, run this in a trusted project on one of the
four systems above. You need Git, curl, tar and the checksum tool for
your system. You do not need Rust.

```sh
curl -fsSL https://github.com/RaunakGengiti2725/veryn./releases/download/v1.0.0-preview.1/install.sh | sh
```

This runs a shell script from the release. To inspect it first, save the
script and read it before running it with `sh`. Its SHA-256 values cover
the archive and executable. Trust in the script still depends on the
release publisher.

From the project root, run `.git/veryn/bin/veryn`. In a linked worktree,
use the path the installer prints. To type just `veryn`, copy the last
line it prints into the same terminal. It adds the absolute directory
to PATH for this session. If that copy already comes first on PATH,
the installer prints just `veryn`.

To use an existing directory you control instead, replace the final
`sh` in the pipeline with `sh -s -- "$folder"` after setting `folder`.
The installer leaves your shell profile alone and refuses to overwrite
a different program. A repeat run checks the local file without downloading
the archive again. When updating, move the old executable aside first.
If a download was interrupted, check that no install is running before
removing the leftover `.veryn-install` directory beside the executable.

## Claude Code

In Claude Code, add the marketplace and install the plugin. Choose
project scope for the trusted project you want to review.

```text
/plugin marketplace add RaunakGengiti2725/veryn.
/plugin install veryn
```

The plugin includes the skill and two advisory hooks. Until the published
release checksums are in the plugin, it reports that no release is pinned
and downloads nothing. With those checksums, the first session in each
Git project downloads and checks the binary once. Later sessions check the
local copy. After `Edit`, `Write`, `MultiEdit` or `NotebookEdit`, the hook
runs `veryn --agent` offline and leaves the edit in place. An edit made
by a shell command does not start the hook.
The agent waits for the check after each edit made with those tools.
On one Mac, two checks of Documenso took about 13 seconds each under the
default 20-second limit. The policy file in that test named no rules.
With rules, a check of a project this large can reach the limit before
the permission checks are compared. The hook then reports an incomplete
check. It always uses the default limit. For more time, run
`.git/veryn/bin/veryn check --budget 60` yourself at the project root.
Other projects may take more or less time.

The hook shows you a notice for findings, incomplete checks and errors.
It also sends fixed advice to the agent. For findings and incomplete
checks it asks the agent to run `veryn --agent` to inspect the details.
The notice itself contains no code or paths from the report. Findings
appear after every edit. With Python 3 and a session ID, the hook keeps
a fingerprint under the Git directory. It skips a notice for an incomplete
check or error only when the result matches the previous check in that
session. If the hook cannot use that state, it shows the notice again.
A quiet hook does not approve the change. Use either the plugin or the
separate Claude Code hooks from setup to avoid checking each edit twice.

The plugin does not change your terminal PATH. After the first successful
session, run `.git/veryn/bin/veryn` at the project root. In a linked
worktree, use `"$(git rev-parse --absolute-git-dir)/veryn/bin/veryn"`.
We have tested these hooks with simulated events only.

## Add the review skill to a project

With Node.js and npm available, run `npx skills add RaunakGengiti2725/veryn.`
from the project you want to review. Keep the final period. This fetches
review instructions only. It does not install the executable or enable
hooks. Install the binary first and make it available to your agent.

Choose your agent and project scope when prompted. If you want to select
the skill by name, use the full folder path so the installer copies only
the skill directory.

```sh
npx skills add "RaunakGengiti2725/veryn./skills/veryn" --skill veryn
```

We have checked local skill discovery only. The public installation uses
the network. Review the files it adds before committing them. The check
runs locally, but your agent can share the report with its model. Review
your agent's privacy settings.

## Supply chain

CI runs `cargo-deny` daily and on changes to dependency manifests, the lockfile,
the policy or its workflow. It checks licenses, dependency bans and sources.
The separate advisory check is optional for merges because new advisories can
affect dependencies even when the lockfile stays the same.

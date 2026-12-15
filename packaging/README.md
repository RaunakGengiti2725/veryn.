# Packaging

Install and reproducibility tooling for the `veryn` binary. **Nothing here has
been published**: there is no tap, no crates.io entry, no hosted install script
and no release yet. Everything is tested offline against local files.

Run all offline tests (no network, no build, under a minute):

```sh
sh packaging/test.sh
```

## What the release workflow produces today

Read from `.github/workflows/release.yml`; every piece below follows it.

- Targets: `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu`,
  `aarch64-apple-darwin`, `x86_64-apple-darwin`. No Windows, no musl.
- Archive: `veryn-<tag>-<target>.tar.gz`, where `<tag>` is the pushed tag
  including its `v`. It holds `veryn`, the `LICENSE-*` files and
  `docs/install.md` at the top level, with no enclosing directory.
- Checksum: one `<archive>.sha256` file per archive, holding a single
  `sha256sum`-style line. There is no combined checksums file.
- The binaries are unsigned, and the binary has no version or help flag.

## Homebrew formula (`homebrew/`)

- `veryn.rb.in` is the template. `generate.sh RELEASE_DIR TAG [BASE_URL]`
  fills in the version, the four URLs and the four SHA-256 values from a
  directory of release archives, and refuses an archive that does not match
  its `.sha256` file.
- `veryn.rb` is an **example** generated from fake local archives. Its URLs
  point at `example.invalid` and it cannot be installed.
- The formula's test runs the binary with no arguments and expects the usage
  text and exit status 64, because there is no version flag to call.

Test: `sh packaging/homebrew/test.sh` (checks Ruby syntax when `ruby` exists).
`brew audit` and `brew install` have not been run: the formula needs a real
release and a machine with Homebrew.

For a real release, download the eight release files into one directory, then:

```sh
sh packaging/homebrew/generate.sh path/to/release-files v1.2.3 > veryn.rb
```

## cargo-binstall metadata (`binstall/`)

`veryn-cli.metadata.toml` is a proposed `[package.metadata.binstall]` table for
`crates/veryn-cli/Cargo.toml`. It is not applied. `check.sh` expands its URL
template for each target in the release workflow and compares the result with
the archive name the workflow builds.

Test: `sh packaging/binstall/check.sh`.

Before `cargo binstall veryn-cli` can work, three more things must be true:

- The crate is on crates.io (the workspace sets `publish = false` today), or
  users pass `--git` with the repository URL.
- The crate version equals the tag without its `v` (the workspace version is
  `0.0.0` today).
- cargo-binstall does not read the `.sha256` files. It checks signatures only
  when the release is signed and the table says so.

## Install script (`install/`)

`install.sh --version TAG [--prefix DIR]` picks the archive for the system,
downloads it and its `.sha256` file over HTTPS, checks the SHA-256, checks the
archive's file list, and copies `veryn` into the prefix (default
`$HOME/.local/bin`). It never uses sudo and never edits shell profiles. Exit
statuses are listed at the top of the script.

What the checksum does and does not do:

- It catches a damaged or cut-off download, and an archive that was swapped
  without its `.sha256` file being swapped too.
- It does **not** prove who published the files. The archive and its checksum
  come from the same place, so whoever controls the release page, or the
  account that uploads to it, can replace both. Only a signature made with a
  key kept off the release host would cover that, and the releases are unsigned.
- The script itself is also a download. Piping it from the network straight
  into a shell runs whatever the server sent, with no check at all. Download
  it, read it, then run it:

```sh
curl --proto '=https' --tlsv1.2 -fsSLO https://example.invalid/install.sh
less install.sh
sh install.sh --version v1.2.3
```

The URL above is a placeholder: the script is not hosted anywhere.

There is no "latest" mode: a tag must be given, because the archive name
contains the tag and finding the newest tag needs a second, unverified lookup.

Test: `sh packaging/install/test.sh` runs the script under `sh`, `dash` and
`bash` (those that exist). `curl`, `wget` and `uname` are replaced by local
stand-ins on a private `PATH`, so the real download code runs but nothing
leaves the machine. `VERYN_INSTALL_BASE_URL` points the script at another
`https://` location; it cannot switch off HTTPS or the checksum.

## Reproducible-build check (`repro/`)

`check.sh` builds the release binary twice with the pinned toolchain,
`--locked` and a cleared environment, in two different target directories, and
compares the SHA-256 of the two binaries. On a difference it prints both
hashes, the sizes and the first differing byte, and exits 1.

```sh
sh packaging/repro/check.sh --self-test   # comparison logic only, no build
sh packaging/repro/check.sh               # two full release builds
```

Result on macOS arm64 with Rust 1.100.1: the two builds are byte-identical, and
so is a clean build from a copy of the source in another directory. Neither the
target directory nor the checkout path reaches the binary. The binary does
contain absolute paths of the Cargo home and, where the `rust-src` component is
installed, of the rustup toolchain, so a build by another user, or with those
directories elsewhere, can differ. `REPRO_RUSTFLAGS` passes flags to both
builds; with the two path-remapping flags from the proposal below those paths
are gone. The check does not compare builds made on two different machines or
operating system versions.

## For the project lead

Changes that belong in files outside `packaging/`; none is applied.

1. `crates/veryn-cli/Cargo.toml`: add the table from
   `binstall/veryn-cli.metadata.toml`, once the crate is to be published.
2. `.github/workflows/release.yml`, `build` job, a new step before the
   `cargo ... build` step. It replaces the Cargo and rustup directories in
   recorded paths with fixed names, so the binary holds no builder-specific
   path. The build command itself stays as it is.

   ```yaml
   - name: Keep builder paths out of the binary
     shell: bash
     run: |
       cargo_home="${CARGO_HOME:-$HOME/.cargo}"
       rustup_home="${RUSTUP_HOME:-$HOME/.rustup}"
       echo "RUSTFLAGS=--remap-path-prefix=$cargo_home=/cargo --remap-path-prefix=$rustup_home=/rustup" >> "$GITHUB_ENV"
   ```

   Tried locally with the same two flags through `REPRO_RUSTFLAGS`: both
   builds were identical and the binary held no path under the home directory.
   Not tried on the CI runners.
3. Release workflow gaps an installer has to work around:
   - no combined checksums file (one request per archive is needed today);
   - no signature, so nothing authenticates the publisher;
   - no Windows or musl target;
   - the archive name contains the tag, so there is no fixed "latest" URL.
4. The binary has no version flag. Homebrew's test and any installer would
   use one to confirm what was installed.
5. Where the Homebrew formula and the install script would be hosted (a tap
   repository, a release asset, a site) is undecided.

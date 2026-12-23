# Check the npm packages

All five packages are private and unpublished. Their names are placeholders
pending registry and trademark checks. The platform directories contain
manifests, not release binaries. To run veryn. today, [build it from source](install.md#install-with-cargo).

## How the launcher selects a binary

`veryn` pins each optional dependency to the workspace version. The launcher
uses Node's platform and architecture to resolve `bin/veryn` in one package.

| Platform | arm64 | x64 |
| --- | --- | --- |
| macOS | `veryn-darwin-arm64` | `veryn-darwin-x64` |
| Linux with glibc | `veryn-linux-arm64-gnu` | `veryn-linux-x64-gnu` |

Linux requires glibc 2.34 or newer. The launcher checks for glibc but
does not enforce the minimum version.

On Linux, the launcher checks `process.report.getReport().header.glibcVersionRuntime`.
It sets `process.report.excludeEnv` to `true` first when Node supports that
option. If the report fails or omits the glibc version, the launcher exits
with status 1. Linux with musl is unsupported. macOS skips this check.

There are no install scripts or fallback downloads. The launcher passes
arguments directly to the binary without a shell, inherits standard streams
and returns the child's exit code. If the binary is missing or cannot start,
the launcher names the package and exits with status 1. If a signal stops
the child, the launcher prints the signal name and exits with status 1.

With the launcher and its platform package installed from the private tarballs,
run `veryn --version` to check the binary's version and `veryn --help` to list its commands.

## Verify the manifests and launcher

From the repository root, with Node on `PATH` and the Rust dependencies cached,
run:

```sh
cargo +1.100.1 test --offline --locked -p veryn-cli --test npm_packaging
```

The tests compare the manifests with Cargo metadata and the release target
matrix. They run the launcher against temporary local stubs, so no npm
install or release binary is needed.

After changing the workspace version, license or repository, regenerate the
manifests, review the diff and rerun the tests without the variable:

```sh
VERYN_BLESS_NPM=1 cargo +1.100.1 test --offline --locked -p veryn-cli --test npm_packaging npm_packages_match_cargo_metadata
git diff -- npm
```

## Release staging

The `npm-pack` job uploads five private tarballs as the `npm-packages`
workflow artifact: the launcher and four platform packages. It does not
publish them or attach them to the GitHub release.

To stage the binaries locally, put all four release archives and their
`.sha256` files in `dist/`. From the repository root, run
`npm/stage.sh dist npm dev` for a non-tag build. For a tag build, replace
`dev` with the tag name. The script checks each archive against its checksum
before extracting `veryn` into the matching platform package's `bin/` directory.

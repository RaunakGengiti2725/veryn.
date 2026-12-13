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

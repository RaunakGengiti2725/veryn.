# veryn.

**veryn. is an experimental local-first tool for reviewing what a code change actually does.** The goal is to show which behavior checks still hold, which findings need attention, and what the tool cannot establish. A skipped or unsupported check is not a pass.

## Current status

Run `veryn analyze <dir>` to inventory a local project. The report lists files, functions and observed calls by language. With a `policy.toml` at the project root, it also shows which calls match the policy. Without one, the report says `no policy`: matching is unavailable, so zero matches tell you nothing about whether checks would pass.

The project inventory uses 19 pinned grammars. Syntax matches use terminal names and do not verify scope. Every syntax-only sink is `Unknown(UnsupportedLanguage)`. A nearby guard is a hint, not evidence. The separate TypeScript analysis can report findings for the subset it models. A call can appear in both views; the project total counts that site once. If enumeration is incomplete, treat observed counts as lower bounds. Check file-level gaps and exclusions before interpreting the totals.

## Build and test

Install [Rust via rustup](https://rustup.rs/). The repository selects the pinned development toolchain. It also tests the locked workspace on Rust 1.98.0. A native C toolchain is required by some dependencies.

```sh
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
```

To check the minimum version locally, install Rust 1.98.0 and run `cargo +1.98.0 test --locked --workspace`.

## Try the CLI

From the checkout root, with the pinned toolchain and locked dependencies already cached:

```sh
cargo +1.100.1 build --offline --locked -p veryn-cli --bin veryn
binary="${CARGO_TARGET_DIR:-target}/debug/veryn"
"$binary" analyze fixtures/universal/mixed
"$binary" analyze fixtures/universal/mixed --format json --pretty --threads 2
"$binary" analyze fixtures/universal/mixed --format=gcc
"$binary" analyze fixtures/ts/cp01_workspace_family --format summary
"$binary" analyze fixtures/ts/cp01_workspace_family --coverage --format=json
```

The mixed example has seven matched sites, all unanalyzed, and one file with an unknown extension. The summary and GCC diagnostics use one-based lines and UTF-8 byte columns. In positioned paths, `%HH` encodes a byte of a delimiter, control character or literal percent sign. Coverage notes without a location do not imply a source position.

The bare command always prints a project summary. Explicit `--format json`, `--format summary` and `--format gcc` preserve the original output for eligible TypeScript projects with a legacy analysis (JSON schema `veryn.analysis/0`). Use `--coverage` to request the project view (`veryn.analysis/1`) even there. Other projects use the project view automatically. `--pretty` indents JSON and cannot be combined with GCC.

Exit status `0` means the CLI wrote a report, including when checks are unknown. Invalid input such as an empty `policy.toml` or another runtime error returns `1`. Incorrect usage returns `64`. Status `2` is reserved.

## Contributing

Keep each change small enough to review on its own. Use a topic branch and open a pull request with the behavior changed, tests run, and any unsupported cases. Add a regression test for behavior changes. Wait for both CI jobs to pass before merging. Use synthetic examples, not private application code or credentials, in issues and fixtures.

## License

Your choice of [MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE).

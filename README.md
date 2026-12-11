# veryn.

**veryn. is an experimental local-first tool for reviewing what a code change actually does.** The goal is to show which behavior checks still hold, which findings need attention, and what the tool cannot establish. A skipped or unsupported check is not a pass.

## Current status

This is an early development snapshot, not a usable analyzer. The Rust workspace contains stable identifiers, canonical output primitives, immutable input snapshots, an evidence ledger, and a parser and validator for a small fixture-only policy format. The CLI does not yet analyze a repository. The first planned demo will check a small TypeScript change end to end. Python and SQL are planned, not supported today.

## Build and test

Install [Rust via rustup](https://rustup.rs/). The repository selects the pinned development toolchain. It also tests the locked workspace on Rust 1.98.0. A native C toolchain is required by some dependencies.

```sh
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
```

To check the minimum version locally, install Rust 1.98.0 and run `cargo +1.98.0 test --locked --workspace`.

## Contributing

Keep each change small enough to review on its own. Use a topic branch and open a pull request with the behavior changed, tests run, and any unsupported cases. Add a regression test for behavior changes. Wait for both CI jobs to pass before merging. Use synthetic examples, not private application code or credentials, in issues and fixtures.

## License

Your choice of [MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE).

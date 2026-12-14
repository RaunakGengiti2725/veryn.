# Determinism

Changing only the worker count or the input order must never change the output bytes of a `veryn` analysis run. Every number in this report names its source, commit, machine and date.

## Measured results

| Source | Evidence | Commit | Inputs | Runs | Differences |
| --- | --- | --- | --- | --- | --- |
| verify | `crates/veryn-verify/tests/determinism.rs` | 9bb7edd1a9893387a4f1786c12f4b44531ab8355 | 42 snapshots (41 TypeScript fixture directories and 1 mixed snapshot with a frontend panic) | worker counts 1, 2, 4 and 10 with 8 input-order seeds each | 0 |
| cli | `crates/veryn-cli/tests/cli_determinism.rs` | 9bb7edd1a9893387a4f1786c12f4b44531ab8355 | 41 TypeScript fixture roots and 1 generated mixed root; 61 fixture roots (41 TypeScript, 19 conformance and 1 universal) | thread counts 1 and 8 with seeds 1, 2 and 3; thread counts 1, 2, 4 and 10 with seeds 1 to 8 (32 JSON runs per root, plus summary, gcc, stats and coverage runs at thread counts 1 and 10 with seeds 1 and 8) | 0 |
| P3 | `benchmarks/results/2026-12-14T103314Z.jsonl` | b0ee0affd123d02d83bb430fdbb36c362a5fec15 | 61 roots | 33 runs per root | 0 of 61 roots |

All three were measured on macos/aarch64 on 2026-12-14 UTC (`verify` and `cli` record Rust 1.100.1; the P3 JSONL records macos/aarch64 with 10 logical CPUs at `2026-12-14T10:41:20Z` and has no toolchain field).

## Reproduce

Run the library determinism suite:

```sh
cargo test -p veryn-verify --test determinism -- --nocapture
```

Run the CLI determinism suite:

```sh
cargo test -p veryn-cli --test cli_determinism -- --include-ignored --nocapture
```

Run the P3 determinism soak harness (defaults: worker counts 1, 2, 4 and 10 and input-order seeds 1 to 8; the recorded soak covered the 61 roots listed in `benchmarks/results/2026-12-14T103314Z.jsonl`):

```sh
cargo bench -p veryn-cli --bench determinism
```

## Not covered

- Only macos/aarch64 was measured, and the only recorded toolchain is Rust 1.100.1 (for the verify and cli rows; the P3 record names none); other operating systems, architectures and toolchains are not covered.
- Incremental analysis is not part of Phase A and is not covered.
- Only worker count and input order vary in these checks; changes to file contents, paths or environment are not covered.

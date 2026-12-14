# Cold analysis baseline

Run from the workspace root to measure five fresh `veryn analyze` processes
on the committed fixtures, or pass one or more local directories:

```sh
cargo bench -p veryn-cli --bench cold_baseline
cargo bench -p veryn-cli --bench cold_baseline -- --runs 3 --threads 2 /path/to/repo
```

The harness reads the inputs without modifying them or using the network.
It writes each run's stats to a fresh Cargo temporary directory. Choose
1 to 100 runs. Omit `--threads` to use the CLI default. Each process starts
cold, but the operating system may cache files. Wall time includes process
startup and output, not compilation. These measurements are not performance
targets or CI gates. They do not measure incremental runs or provide Criterion
statistics.

Each successful directory produces one `veryn-cold-baseline/1` JSON line.
`dir`, `runs` and `threads` identify the input and settings (`null` for
default threads). `files` and `functions` come from discovery. `obligations`
and `unknown_functions` are `null` when deep analysis has no result.
`wall_ms` reports `min`, `median` and `max` in milliseconds. For even run
counts, the median averages the two middle times. `files_per_second` divides
the file count by the median in seconds, or is `null` for zero files or
zero median time. If analysis fails or counts change, the harness reports
the error instead of a summary, continues with other inputs and exits 1.

For peak resident memory on macOS, time the release binary separately
after running the benchmark:

```sh
out=$(mktemp -d)
/usr/bin/time -l "${CARGO_TARGET_DIR:-target}/release/veryn" analyze fixtures \
  --format json --stats-out "$out/fixtures.stats.json" \
  > "$out/fixtures.json" 2> "$out/fixtures.time"
cat "$out/fixtures.time"
```

Read `maximum resident set size` in bytes and `real` in seconds.

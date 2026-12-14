# Identity churn across source edits

On base `9886f7125a3b22d36a279971fe46ed7562632c83`, all four active lanes kept every obligation's identity and verdict through comments, function moves and unused locals. Renaming the entry changed 20 of 250 identities per lane, all rooted in that entry. No verdict changed.

Each case uses the full source file with its own entry and policy. Counts are sums across cases, not distinct sites across the corpus. The test compares each lane with its own unedited report. It does not check whether a verdict is correct or whether two lanes agree.

An identity consists of the slice-root semantic key, site key and obligation ID. The comparison preserves duplicate counts. For a rename, the test matches findings by location and stable requirement instead, then checks all three identity components and the task state.

| Edit | Change |
|---|---|
| E1 | Prepend two comments separated by a blank line. Every finding must move down three lines. |
| E2 | Add an empty function before the original source. The function count must increase by one. |
| E3 | Add the same function at the end instead. |
| E4a, E4b | Insert an unused local at the start of the entry body, first with one name and then with another. |
| E5 | Rename the entry in the source and policy. Only obligations rooted in that entry must change identity. |

## Reproduce the table

Run from the repository root. The test prints the table and optionally writes it to the path in `VERYN_CHURN_REPORT`. An active lane without edit syntax appears as `NotMeasured`, not as zero churn.

```sh
cargo +1.100.1 test --offline --locked -p veryn-verify --test identity_churn -- --include-ignored --nocapture
```

## Results

| Lane | Edit | Cases | Obligations | Stable | Churned | Verdict changes | Exclusions |
|---|---|---:|---:|---:|---:|---:|---|
| oxc/typescript | E1 | 20 | 250 | 250 | 0 | 0 | 0 |
| oxc/typescript | E2 | 20 | 250 | 250 | 0 | 0 | 0 |
| oxc/typescript | E3 | 20 | 250 | 250 | 0 | 0 | 0 |
| oxc/typescript | E4a | 20 | 250 | 250 | 0 | 0 | 0 |
| oxc/typescript | E4b | 20 | 250 | 250 | 0 | 0 | 0 |
| oxc/typescript | E5 | 20 | 250 | 230 | 20 | 0 | 0 |
| tree-sitter/python | E1 | 20 | 250 | 250 | 0 | 0 | 0 |
| tree-sitter/python | E2 | 20 | 250 | 250 | 0 | 0 | 0 |
| tree-sitter/python | E3 | 20 | 250 | 250 | 0 | 0 | 0 |
| tree-sitter/python | E4a | 20 | 250 | 250 | 0 | 0 | 0 |
| tree-sitter/python | E4b | 20 | 250 | 250 | 0 | 0 | 0 |
| tree-sitter/python | E5 | 20 | 250 | 230 | 20 | 0 | 0 |
| tree-sitter/tsx | E1 | 20 | 250 | 250 | 0 | 0 | 0 |
| tree-sitter/tsx | E2 | 20 | 250 | 250 | 0 | 0 | 0 |
| tree-sitter/tsx | E3 | 20 | 250 | 250 | 0 | 0 | 0 |
| tree-sitter/tsx | E4a | 20 | 250 | 250 | 0 | 0 | 0 |
| tree-sitter/tsx | E4b | 20 | 250 | 250 | 0 | 0 | 0 |
| tree-sitter/tsx | E5 | 20 | 250 | 230 | 20 | 0 | 0 |
| tree-sitter/typescript | E1 | 20 | 250 | 250 | 0 | 0 | 0 |
| tree-sitter/typescript | E2 | 20 | 250 | 250 | 0 | 0 | 0 |
| tree-sitter/typescript | E3 | 20 | 250 | 250 | 0 | 0 | 0 |
| tree-sitter/typescript | E4a | 20 | 250 | 250 | 0 | 0 | 0 |
| tree-sitter/typescript | E4b | 20 | 250 | 250 | 0 | 0 | 0 |
| tree-sitter/typescript | E5 | 20 | 250 | 230 | 20 | 0 | 0 |

# Choose a schema

Read the `schema` field in a JSON document and match it to a row below.
These JSON Schema Draft 2020-12 files describe only the current formats.
A schema checks the shape of a document, not the accuracy of its findings.

Run the examples from the repository root. Save the comparison's standard
output as `diff.json` before running the brief command. A comparison can
exit with status 3 and still produce valid JSON. The statistics command
writes `counts.json` separately from the report on standard output.

## Schema files

| File | `schema` | Example command | What the schema cannot check |
| --- | --- | --- | --- |
| [veryn.analysis-0.schema.json](veryn.analysis-0.schema.json) | `veryn.analysis/0` | `veryn analyze fixtures/ts/f03_alt_branch_join --format json` | It cannot confirm that the source matches the recorded snapshot. |
| [veryn.analysis-1.schema.json](veryn.analysis-1.schema.json) | `veryn.analysis/1` | `veryn analyze fixtures/universal/mixed --format json` | It cannot tell whether the inventory includes every source file. |
| [veryn.diff-0.schema.json](veryn.diff-0.schema.json) | `veryn.diff/0` | `veryn diff fixtures/ts/f03_alt_branch_join fixtures/ts/f03_twin --format json` | It cannot verify how the comparison paired obligations across revisions. |
| [veryn.agent-brief-0.schema.json](veryn.agent-brief-0.schema.json) | `veryn.agent-brief/0` | `veryn review --for-agent diff.json --format json` | It cannot verify that the brief groups entries from the original comparison correctly. |
| [veryn.shadow-0.schema.json](veryn.shadow-0.schema.json) | `veryn.shadow/0` | `veryn shadow fixtures/shadow/basic --bot review-bot --format json` | It cannot tell whether two reviewers found the same problem. |
| [veryn.links-0.schema.json](veryn.links-0.schema.json) | `veryn.links/0` | `veryn links fixtures/links/typescript` | It cannot tell whether a request reaches a handler at runtime. |
| [veryn.links-rpc-0.schema.json](veryn.links-rpc-0.schema.json) | `veryn.links-rpc/0` | `veryn links --rpc fixtures/links-rpc/go` | It cannot tell which server handles a call. |
| [veryn-stats-1.schema.json](veryn-stats-1.schema.json) | `veryn-stats/1` | `veryn analyze fixtures/universal/mixed --format json --stats-out counts.json` | It cannot check that the counts add up. |
| [veryn-policy-0.schema.json](veryn-policy-0.schema.json) | None | `veryn init fixtures/ts/f03_alt_branch_join --print` | It cannot detect cycles between implications. |

The policy is TOML input, not a JSON report. It uses `schema_version = 0`
instead of `schema`. The last command prints a draft with commented proposals.
It does not write `policy.toml`. Review the proposals before using them.

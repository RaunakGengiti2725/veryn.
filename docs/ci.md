# Run veryn in CI

Pin the action to a full commit SHA by replacing `<commit-sha>` with the
reviewed revision. Set `version` to a published release tag that has an
archive for your runner. The tag below illustrates the syntax.

```yaml
name: Analyze checkout
on: pull_request
permissions:
  contents: read
jobs:
  analyze:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@d23441a48e516b6c34aea4fa41551a30e30af803 # v6
      - uses: RaunakGengiti2725/veryn/action@<commit-sha>
        with:
          version: v0.1.0
          path: .
          format: gcc
```

The action returns the exit status of `veryn analyze`. Read the report to
see which properties remain unknown. See [action inputs](../action/README.md)
for output formats and runner requirements.

## Require owner review

Add these lines to `CODEOWNERS`, replace `@your-team` with the responsible
team and require code owner approval in your branch rules.

```text
/.veryn/ @your-team
/.claude/ @your-team
```

Policy files in `.veryn/` can change what the project asks veryn to check.
Have owners review policy changes separately from the code they govern.

Agent hook settings in `.claude/` can change which local commands run and
when they run. Have owners review those changes before teammates enable them.

## What this action does not do yet

- It does not fail the job on findings: veryn analyze exits 0 whenever the analysis completes, even when obligations are StaticCandidate, Unknown or Unresolved, so a passing check means the analysis ran, not that any property holds.
- It uses the policy in the checked-out tree, not a trusted-base policy.
- It provides neither a `merge_group` gate nor an exact merge-tree verdict.
- It does not support SARIF output and upload or Windows runners.
- The action has only static tests and local shell probes. It has never run on a hosted runner.
- The checksum file comes from the same release, so it detects corruption but not tampering. Signed provenance is planned for a later release.

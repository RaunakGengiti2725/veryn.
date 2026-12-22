# Run veryn in CI

The first release has not yet been published. The download step cannot
run successfully yet. For now, [build and run veryn offline](install.md).

Once a release is available, pin the action to a full commit SHA by
replacing `<commit-sha>` with the
reviewed revision. Set `version` to a published release tag that has an
archive for your runner. The tag below illustrates the syntax.

Keep the final period in the repository name `veryn.` before `/action` or
`/action/comment`.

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
      - uses: RaunakGengiti2725/veryn./action@<commit-sha>
        with:
          version: v1.0.0-preview.1
          path: .
          format: gcc
```

The action returns the exit status of `veryn analyze`. Read the report to
see which properties remain unknown. See [action inputs](../action/README.md)
for output formats and runner requirements.

## Require owner review

Add these lines to `CODEOWNERS`, replace `@your-team` with the responsible
team and require code owner approval in your branch rules. Keep `CODEOWNERS`
in `.github` so the second line protects the owner list too.

```text
/policy.toml @your-team
/.github/ @your-team
/.claude/ @your-team
/.cursor/ @your-team
/.codex/ @your-team
/.opencode/ @your-team
```

With `path: services/api`, use `/services/api/policy.toml @your-team` on
the first line. A policy change can remove a check, so it needs owner
review. The workflow decides whether veryn. runs at all. Review changes to
agent settings and plugins because they can change which checks run.

## What this action does not do yet

- It does not fail the job on findings: veryn analyze exits 0 whenever the analysis completes, even when obligations are StaticCandidate, Unknown or Unresolved, so a passing check means the analysis ran, not that any property holds.
- It uses the policy in the checked-out tree, not a trusted-base policy.
- It provides neither a `merge_group` gate nor an exact merge-tree verdict.
- It does not support SARIF output and upload or Windows runners.
- The action has only static tests and local shell probes. It has never run on a hosted runner. We have not verified whether hosted runners accept the final period in `veryn.` in a `uses:` reference.
- The checksum file comes from the same release, so it detects corruption but not tampering. Signed provenance is planned for a later release.

# Analyze a checkout with veryn

The composite action downloads a release archive, checks its SHA-256 digest,
extracts `veryn` and runs `veryn analyze`. It returns the command's exit status.

It does not fail the job on findings: veryn analyze exits 0 whenever the analysis completes, even when obligations are StaticCandidate, Unknown or Unresolved, so a passing check means the analysis ran, not that any property holds.

| Input | Value |
| --- | --- |
| `version` | Required release tag, such as `v1.0.0-preview.1`. Start with an ASCII letter or digit. Use only those characters and `.`, `_` or `-`. `latest` is not allowed. |
| `path` | Project directory. Defaults to `.`. |
| `format` | `gcc` (default), `json` or `summary`. |
| `repository` | Release source. Defaults to `RaunakGengiti2725/veryn.`. Use only a repository you trust to supply executable code. |

Use a Linux or macOS runner (X64 or ARM64) with Bash, `gh`, `tar` and
`sha256sum` (Linux) or `shasum` (macOS). Run the action once per job:
it expects a fresh `$RUNNER_TEMP/veryn` directory.

See the [workflow example and limitations](../docs/ci.md) before use.
The action has not run on a hosted runner.

## Comment on pull requests

Use `action/comment` to post one comment and update it in place on later
runs. The action updates only comments by `author` (default:
`github-actions[bot]`). Login comparisons ignore case, but the marker must
match exactly. The action ignores comments by anyone else, even if they
carry the same marker. Use a login of 1 to 39 ASCII letters, digits,
underscores or hyphens, starting with a letter or digit. An optional
`[bot]` suffix does not count toward the limit.

Pin the action to a commit and choose a release that includes `veryn comment
--map-url`, `veryn diff --before-out --after-out` and `veryn view --3d`.
Keep the two checkouts separate and serialize runs for each pull request so
two jobs cannot both create the first comment.

```yaml
on: pull_request
permissions:
  contents: read
  pull-requests: write
concurrency: veryn-comment-${{ github.event.pull_request.number }}
jobs:
  comment:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@d23441a48e516b6c34aea4fa41551a30e30af803 # v6
        with:
          ref: ${{ github.event.pull_request.head.sha }}
          path: head
          persist-credentials: false
      - uses: actions/checkout@d23441a48e516b6c34aea4fa41551a30e30af803 # v6
        with:
          ref: ${{ github.event.pull_request.base.sha }}
          path: base
          persist-credentials: false
      - uses: RaunakGengiti2725/veryn./action/comment@<commit-sha>
        with:
          version: v1.0.0-preview.1
          pr: ${{ github.event.pull_request.number }}
          base: base
          head: head
```

After posting, the check fails exactly when `veryn diff` exits 3. Exit 0
passes. A green check does not say that every write was judged. If
`veryn diff` exits 0 and a write had no established check on either side, the
check is green and the headline of the comment is
`veryn. diff: not everything could be judged`. Other diff errors stop the job
before posting. Pull requests from
forks get a read-only token, so posting fails there.

If a run stops before posting, the previous comment stays unchanged. It
may describe an older commit, and the comment does not say which one.
Check the job result for the pull request’s current commit.

By default, the action uploads `veryn-map.html` as the `veryn-map` artifact
for seven days and links it from the comment. Set `map: "false"` under
`with:` to skip generating and uploading the map. The action accepts only
`"true"` and `"false"` for this input.

If rendering or uploading fails, for example because the release cannot read
this kind of report, or if the action cannot build a valid HTTPS artifact
link, the action logs a warning and posts the comment without the map. The
diff still determines the verdict.

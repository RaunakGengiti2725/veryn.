# Analyze a checkout with veryn

The composite action downloads a release archive, checks its SHA-256 digest,
extracts `veryn` and runs `veryn analyze`. It returns the command's exit status.

It does not fail the job on findings: veryn analyze exits 0 whenever the analysis completes, even when obligations are StaticCandidate, Unknown or Unresolved, so a passing check means the analysis ran, not that any property holds.

| Input | Value |
| --- | --- |
| `version` | Required release tag, such as `v0.1.0`. Start with an ASCII letter or digit. Use only those characters and `.`, `_` or `-`. `latest` is not allowed. |
| `path` | Project directory. Defaults to `.`. |
| `format` | `gcc` (default), `json` or `summary`. |
| `repository` | Release source. Defaults to `RaunakGengiti2725/veryn`. Use only a repository you trust to supply executable code. |

Use a Linux or macOS runner (X64 or ARM64) with Bash, `gh`, `tar` and
`sha256sum` (Linux) or `shasum` (macOS). Run the action once per job:
it expects a fresh `$RUNNER_TEMP/veryn` directory.

See the [workflow example and limitations](../docs/ci.md) before use.
The action has not run on a hosted runner.

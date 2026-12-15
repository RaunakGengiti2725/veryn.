# Compare veryn findings with review bot comments

Run `veryn shadow` on your team's saved pull requests to see where veryn
and your current review bot flagged the same lines. The tally compares
locations only. It cannot tell you whether two reviewers found the same
problem or whether either was right.
The summary escapes Unicode line separators and bidirectional formatting marks in pull request names and bot logins.

```text
usage: veryn shadow <dir> --bot <login> [--format <summary|json>]
```

Try the sample from the repository root:

```sh
veryn shadow fixtures/shadow/basic --bot review-bot
veryn shadow fixtures/shadow/basic --bot review-bot --format json
```

## Prepare the inputs

Create one directory per pull request. Use a UTF-8 name without control
characters. The command skips hidden entries and regular files at the top
level. It follows directory symlinks and sorts PR names by their UTF-8 bytes.

```text
reviews/
  pr-1/
    veryn-diff.json
    bot-comments.json
  pr-2/
    veryn-diff.json
    bot-comments.json
```

1. Run `veryn diff <base> <head> --format json` at the repository root.
   Point both arguments at checkout roots for the revisions the bot reviewed.
   Save the output as `veryn-diff.json` for that PR.
   The tally reads `veryn.diff/0`, including reports from a diff that
   exited with code 3.
2. Save the GitHub REST API pull request review comments for that PR as
   `bot-comments.json`. Flatten all pages into one JSON array. The command
   reads local files only and makes no network requests.

Each comment needs a string `path`. The optional `line` and `start_line`
fields accept positive integers up to 4294967295 or null. `side` and
`user.login` accept strings or null. `user` can be an object, null or
absent. The tally ignores comment bodies and all other fields.

```json
[
  {
    "path": "src/workspace.ts",
    "start_line": 3,
    "line": 6,
    "side": "RIGHT",
    "user": {"login": "review-bot"}
  }
]
```

This comment matches a finding on line 5 of `src/workspace.ts` in the
same PR. A finding on line 7 does not match, even in the same function.
The diff contains no function spans, so exact locations can undercount
overlap. The `same file` count bounds how many additional bot-only comments
might overlap if you compared whole functions instead.

## Read the tally

The default summary lists each PR and the totals. JSON (`veryn.shadow/0`)
also lists each finding in diff order with its `id`, `class`, `at` and
`matched_comments`. A finding can match several comments and a comment can
match several findings. Each side counts each item once.

| Field or rule | Meaning |
| --- | --- |
| `findings` | Diff entries with `attention: true` and a non-null `head`. The location comes from `head.at` (`path:line:column`). |
| `removed` | Entries with `attention: true` and a null `head`. They never count as findings or matches. |
| `bot_comments` | Comments whose `user.login` exactly matches `--bot`, including case. |
| `other_comments` | All other comments, including those without a login. |
| `unplaced` | Bot comments with a missing or null `line`, including outdated and file-level comments, or with `side` set to `LEFT`. These never match. |
| Placed range | Both endpoints count. Use the smaller and larger of `start_line` and `line`, or just `line` if `start_line` is absent or null. |
| Match | Within one PR, the paths match byte for byte and the finding's line falls in the placed range. Columns do not affect the match. |
| `findings_both` | Findings with at least one matching bot comment. |
| `veryn_only` | Findings with no matching bot comment. |
| `comments_both` | Placed bot comments with at least one matching finding. |
| `bot_only` | Placed bot comments with no matching finding. |
| `bot_only_same_file` | Bot-only comments in a file with at least one finding in that PR. |
| `diff` | First applicable status: `not_comparable` if `comparable` is false, `policy_changed` if the policy changed, `incomplete` if `complete` is false, otherwise `complete`. |
| `incomplete_diffs` | PRs with any status other than `complete`. |
| `paths_disjoint` | The totals include findings and bot comments, but no PR has a bot comment and a finding in the same file. This check includes unplaced bot comments. |

If `paths_disjoint` is true, the summary warns you to check the input
roots. GitHub paths start at the repository root. If you compare just
`services/api`, veryn reports `src/workspace.ts` where GitHub reports
`services/api/src/workspace.ts`. The tally treats those as different files.

Totals sum the PR counts. The summary divides all bot comments by the
number of PRs and truncates the result to two decimal places. If any
diff is incomplete, not comparable or under a changed policy, the summary
warns that veryn's findings for those PRs are not a full list.

## Exit codes

- `0`: The command wrote the tally, even if some diffs were incomplete.
- `1`: An input or output error occurred. Missing files, invalid reports
  and directories with no PRs produce no partial tally.
- `64`: The arguments were invalid. Supply one directory and one nonempty
  bot login without control characters.

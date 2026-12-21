#!/usr/bin/env bash
set -euo pipefail
export LC_ALL=C

PR=${1:-}
BODY=${2:-}
marker='<!-- veryn-comment v1 -->'
if ! [[ "$PR" =~ ^[1-9][0-9]{0,9}$ && "${GITHUB_REPOSITORY:-}" =~ ^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$ ]]; then
  echo "veryn comment action: expected a pull request number and owner/repository" >&2
  exit 2
fi
login='^[A-Za-z0-9][A-Za-z0-9_-]{0,38}(\[bot\])?$'
if ! [[ "${AUTHOR:-}" =~ $login ]]; then
  echo "veryn comment action: expected a GitHub login with an optional [bot] suffix for author" >&2
  exit 2
fi
if [[ ! -f "$BODY" || "$(head -n 1 < "$BODY")" != "$marker" ]]; then
  echo "veryn comment action: expected an author and a marked comment file" >&2
  exit 2
fi

# Finish listing all pages before deciding whether to create a comment.
rows=$(gh api --paginate "repos/$GITHUB_REPOSITORY/issues/$PR/comments" --jq '.[] | [.id, .user.login, (.body | split("\n") | .[0])] | @tsv')
ids=$(
  while IFS=$'\t' read -r id login first; do
    [[ "$id" =~ ^[1-9][0-9]*$ && "$first" == "$marker" ]] || continue
    shopt -s nocasematch
    if [[ "$login" == "$AUTHOR" ]]; then
      printf '%s\n' "$id"
    fi
    shopt -u nocasematch
  done <<< "$rows" | sort -nu
)
if [[ -z "$ids" ]]; then
  gh api -X POST "repos/$GITHUB_REPOSITORY/issues/$PR/comments" -F "body=@$BODY" > /dev/null
else
  ID=${ids%%$'\n'*}
  if [[ "$ids" != "$ID" ]]; then
    others=${ids#*$'\n'}
    echo "veryn comment action: also found sticky comments ${others//$'\n'/ }, left unchanged" >&2
  fi
  gh api -X PATCH "repos/$GITHUB_REPOSITORY/issues/comments/$ID" -F "body=@$BODY" > /dev/null
fi

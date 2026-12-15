#!/bin/sh
# Offline test for check.sh: the real proposal and workflow agree, and each
# kind of disagreement is noticed.
#
#   sh packaging/binstall/test.sh
set -eu

here=$(cd "$(dirname "$0")" && pwd)
proposal=$here/veryn-cli.metadata.toml
workflow=$here/../../.github/workflows/release.yml
T=$(mktemp -d)
trap 'rm -rf "$T"' EXIT

fail() {
    printf 'FAIL %s\n  status: %s\n  output: %s\n' "$1" "$status" "$out" >&2
    exit 1
}

# expect NAME STATUS TEXT PROPOSAL WORKFLOW
expect() {
    status=0
    out=$(sh "$here/check.sh" "$4" "$5" 2>&1) || status=$?
    [ "$status" -eq "$2" ] || fail "$1: expected status $2"
    case $out in *"$3"*) ;; *) fail "$1: expected message: $3" ;; esac
}

# changed FILE SED_EXPRESSION: print a copy of FILE with one edit; the edit
# must change something.
changed() {
    sed "$2" "$1" >"$T/changed"
    if cmp -s "$1" "$T/changed"; then
        status=
        out=
        fail "fixture edit changed nothing: $2"
    fi
    cat "$T/changed"
}

expect 'real files' 0 'ok        veryn-v1.2.3-x86_64-apple-darwin.tar.gz' "$proposal" "$workflow"
[ "$(printf '%s\n' "$out" | grep -c '^ok ')" -eq 4 ] || fail 'expected four ok lines'

# Proposals that no longer match the workflow: exit 1.
changed "$proposal" 's/veryn-v{ version }/veryn-{ version }/' >"$T/p1.toml"
expect 'archive name without the v' 1 'MISMATCH  x86_64-unknown-linux-gnu' "$T/p1.toml" "$workflow"
# Right for the first target only: every target must be checked.
changed "$proposal" 's/-{ target }\.tar/-x86_64-unknown-linux-gnu.tar/' >"$T/p2.toml"
expect 'only the first target matches' 1 'MISMATCH  x86_64-apple-darwin' "$T/p2.toml" "$workflow"
changed "$proposal" 's/^pkg-fmt = "tgz"/pkg-fmt = "zip"/' >"$T/p3.toml"
expect 'another pkg-fmt' 1 'MISMATCH  pkg-fmt' "$T/p3.toml" "$workflow"
changed "$proposal" 's/^bin-dir = "/bin-dir = "veryn\//' >"$T/p4.toml"
expect 'another bin-dir' 1 'MISMATCH  bin-dir' "$T/p4.toml" "$workflow"
changed "$proposal" 's/^pkg-url = .*/pkg-url = "https:\/\/example.invalid\/{ name }.tar.gz"/' >"$T/p5.toml"
expect 'unknown placeholder' 2 'unexpanded placeholder' "$T/p5.toml" "$workflow"
changed "$proposal" '/^pkg-url/d' >"$T/p6.toml"
expect 'no pkg-url' 2 'no pkg-url' "$T/p6.toml" "$workflow"

# Workflows that changed under the proposal.
changed "$workflow" 's/- target: x86_64-apple-darwin/- target: x86_64-pc-windows-msvc/' >"$T/w1.yml"
expect 'one changed target' 1 'the workflow targets changed' "$proposal" "$T/w1.yml"
# shellcheck disable=SC2016 # the dollar signs below are the workflow's own text
changed "$workflow" 's/archive="veryn-\$version-\$TARGET.tar.gz"/archive="veryn-$TARGET-$version.tar.gz"/' >"$T/w2.yml"
expect 'archive name reordered' 2 'no archive name' "$proposal" "$T/w2.yml"
# shellcheck disable=SC2016
changed "$workflow" 's/gh release create "\$GITHUB_REF_NAME"/gh release create "release-$GITHUB_REF_NAME"/' >"$T/w3.yml"
expect 'release under another name' 2 'no longer created under the tag name' "$proposal" "$T/w3.yml"
# shellcheck disable=SC2016
changed "$workflow" 's/tar -czf "..\/dist\/\$archive" veryn /tar -czf "..\/dist\/$archive" bin\/veryn /' >"$T/w4.yml"
expect 'binary packed in a directory' 2 'no longer packed at the top' "$proposal" "$T/w4.yml"
changed "$workflow" '/- target:/d' >"$T/w5.yml"
expect 'no targets' 2 'no matrix targets' "$proposal" "$T/w5.yml"

echo 'binstall tests passed'

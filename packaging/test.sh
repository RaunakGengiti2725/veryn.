#!/bin/sh
# Run every offline packaging test. No network, no build.
#
#   sh packaging/test.sh
set -eu

here=$(cd "$(dirname "$0")" && pwd)
T=$(mktemp -d)
trap 'rm -rf "$T"' EXIT

sh "$here/homebrew/test.sh"
sh "$here/install/test.sh"
sh "$here/repro/check.sh" --self-test

sh "$here/binstall/check.sh"
# The check must notice a template that no longer matches the workflow.
sed 's/veryn-v{ version }/veryn-{ version }/' "$here/binstall/veryn-cli.metadata.toml" >"$T/bad.toml"
if sh "$here/binstall/check.sh" "$T/bad.toml" >/dev/null; then
    echo 'FAIL: binstall check accepted a wrong archive name' >&2
    exit 1
fi
echo 'binstall check passed (and rejects a wrong archive name)'

if command -v shellcheck >/dev/null 2>&1; then
    shellcheck "$here"/test.sh "$here"/*/*.sh
    echo 'shellcheck passed'
else
    echo 'shellcheck not installed: skipped'
fi

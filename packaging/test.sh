#!/bin/sh
# Run every offline packaging test. No network, no build.
#
#   sh packaging/test.sh
set -eu

here=$(cd "$(dirname "$0")" && pwd)

sh "$here/homebrew/test.sh"
sh "$here/binstall/test.sh"
sh "$here/repro/test.sh"
sh "$here/install/test.sh"

if command -v shellcheck >/dev/null 2>&1; then
    shellcheck "$here"/*.sh "$here"/*/*.sh
    echo 'shellcheck passed'
else
    echo 'shellcheck not installed: skipped'
fi

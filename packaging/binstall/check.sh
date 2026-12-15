#!/bin/sh
# Check that the proposed cargo-binstall table names the files the release
# workflow really uploads. Reads two files; builds and downloads nothing.
#
#   check.sh [PROPOSAL.toml [release.yml]]
#
# Exit status: 0 they agree, 1 they do not, 2 a file could not be read as expected.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
proposal=${1:-$here/veryn-cli.metadata.toml}
workflow=${2:-$here/../../.github/workflows/release.yml}
version=1.2.3 # any version: both sides are expanded with the same one

die() {
    printf 'binstall-check: %s\n' "$1" >&2
    exit 2
}

# value KEY: the quoted value of KEY in the proposal.
value() {
    sed -n "s/^$1 = \"\(.*\)\"\$/\1/p" "$proposal"
}

pkg_url=$(value pkg-url)
[ -n "$pkg_url" ] || die "no pkg-url in $proposal"

# From the workflow: the matrix targets, the archive name and the packed files.
targets=$(sed -n 's/^ *- target: *//p' "$workflow")
[ -n "$targets" ] || die "no matrix targets in $workflow"
# shellcheck disable=SC2016 # the dollar signs are the workflow's own text
name_template=$(sed -n 's/^ *archive="\(veryn-\$version-\$TARGET[^"]*\)"$/\1/p' "$workflow")
[ -n "$name_template" ] || die "no archive name in $workflow"
grep -q "^ *gh release create \"\$GITHUB_REF_NAME\" " "$workflow" ||
    die "the release is no longer created under the tag name in $workflow"
# shellcheck disable=SC2016 # matches the workflow's own text
grep -q 'tar -czf "../dist/$archive" veryn ' "$workflow" ||
    die "the binary is no longer packed at the top of a .tar.gz in $workflow"

bad=0
# The Homebrew template and the install script name these four targets.
known='x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu aarch64-apple-darwin x86_64-apple-darwin'
# shellcheck disable=SC2086 # both lists are split into lines on purpose
if [ "$(printf '%s\n' $targets | sort)" != "$(printf '%s\n' $known | sort)" ]; then
    printf 'MISMATCH  the workflow targets changed: update homebrew/veryn.rb.in and install/install.sh\n'
    bad=1
fi
for target in $targets; do
    # The workflow uses the tag as the version part of the name.
    want=$(printf '%s\n' "$name_template" | sed -e "s/\$version/v$version/" -e "s/\$TARGET/$target/")
    got=$(printf '%s\n' "$pkg_url" | sed -e "s/{ version }/$version/g" -e "s/{ target }/$target/g")
    case $got in *[{}]*) die "unexpanded placeholder in $got" ;; esac
    want_url=https://github.com/RaunakGengiti2725/veryn./releases/download/v$version/$want
    if [ "$got" = "$want_url" ]; then
        printf 'ok        %s\n' "$want"
    else
        printf 'MISMATCH  %s\n  workflow: %s\n  proposal: %s\n' "$target" "$want_url" "$got"
        bad=1
    fi
done
if [ "$(value pkg-fmt)" != tgz ]; then
    printf 'MISMATCH  pkg-fmt is "%s", the workflow packs .tar.gz (tgz)\n' "$(value pkg-fmt)"
    bad=1
fi
if [ "$(value bin-dir)" != '{ bin }{ binary-ext }' ]; then
    printf 'MISMATCH  bin-dir is "%s", the binary is at the top of the archive\n' "$(value bin-dir)"
    bad=1
fi
exit "$bad"

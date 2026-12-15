#!/bin/sh
# Write the Homebrew formula for one release to standard output.
#
#   generate.sh RELEASE_DIR TAG [BASE_URL]
#
# RELEASE_DIR holds the four archives of the release and their .sha256 files,
# named as the release workflow names them. TAG is the release tag (v1.2.3).
# BASE_URL defaults to the project's release download URL; with any other
# value the formula is marked as an example.
#
# Exit status: 0 written, 2 bad usage, 5 a release file is missing or does not
# match its .sha256 file.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=/dev/null
. "$here/../lib.sh"

RELEASES='https://github.com/RaunakGengiti2725/veryn./releases/download'
TARGETS='aarch64-apple-darwin x86_64-apple-darwin aarch64-unknown-linux-gnu x86_64-unknown-linux-gnu'

die() {
    printf 'generate: %s\n' "$2" >&2
    exit "$1"
}

[ $# -eq 2 ] || [ $# -eq 3 ] || die 2 'usage: generate.sh RELEASE_DIR TAG [BASE_URL]'
dir=$1
tag=$2
base=${3:-$RELEASES}

# TAG and BASE_URL are pasted into the formula: accept only plain values.
# The tag pattern is the one install/install.sh accepts.
case $tag in *[!0-9A-Za-z.-]*) die 2 'the tag must look like v1.2.3' ;; esac
[ "${#tag}" -le 64 ] || die 2 'the tag must look like v1.2.3'
n='(0|[1-9][0-9]*)'
printf '%s\n' "$tag" | grep -Eqx "v$n\.$n\.$n(-[0-9A-Za-z]+(\.[0-9A-Za-z]+)*)?" ||
    die 2 'the tag must look like v1.2.3'
case $base in
*[!0-9A-Za-z._~:/%-]*) die 2 'the base URL has characters that are not allowed' ;;
https://?*) ;;
*) die 2 'the base URL must start with https://' ;;
esac

set -- -e "s|@TAG@|$tag|g" -e "s|@BASE@|${base%/}|g"
for target in $TARGETS; do
    archive=veryn-$tag-$target.tar.gz
    [ -f "$dir/$archive" ] || die 5 "missing $archive"
    [ -f "$dir/$archive.sha256" ] || die 5 "missing $archive.sha256"
    hash=$(sha256_of "$dir/$archive")
    [ "$(cat "$dir/$archive.sha256")" = "$hash  $archive" ] ||
        die 5 "$archive does not match $archive.sha256"
    set -- "$@" -e "s|@SHA_$target@|$hash|g"
done

printf '# Generated for %s by packaging/homebrew/generate.sh. Edit veryn.rb.in, not this file.\n' "$tag"
if [ "${base%/}" != "$RELEASES" ]; then
    printf '# EXAMPLE ONLY: the URLs below are not the project release page. Do not install.\n'
fi
sed "$@" "$here/veryn.rb.in"

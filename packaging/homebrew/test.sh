#!/bin/sh
# Offline test for generate.sh: fake archives in, formula out.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
tag=v0.0.0-example
base=https://example.invalid/releases/download
T=$(mktemp -d)
trap 'rm -rf "$T"' EXIT

fail() {
    printf 'FAIL: %s\n' "$1" >&2
    exit 1
}

sha256_of() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | cut -d ' ' -f 1
    else
        shasum -a 256 "$1" | cut -d ' ' -f 1
    fi
}

# Fake archives with the layout the release workflow packs.
mkdir -p "$T/payload/docs" "$T/release"
echo apache >"$T/payload/LICENSE-APACHE"
echo mit >"$T/payload/LICENSE-MIT"
echo doc >"$T/payload/docs/install.md"
for target in aarch64-apple-darwin x86_64-apple-darwin aarch64-unknown-linux-gnu x86_64-unknown-linux-gnu; do
    printf '#!/bin/sh\necho "fake veryn for %s"\n' "$target" >"$T/payload/veryn"
    archive=veryn-$tag-$target.tar.gz
    (cd "$T/payload" && tar -czf "$T/release/$archive" veryn LICENSE-APACHE LICENSE-MIT docs/install.md)
    printf '%s  %s\n' "$(sha256_of "$T/release/$archive")" "$archive" >"$T/release/$archive.sha256"
done

sh "$here/generate.sh" "$T/release" "$tag" "$base" >"$T/veryn.rb" || fail 'generate.sh failed'
if grep -q '@' "$T/veryn.rb"; then fail 'a placeholder was left in the formula'; fi
grep -q '^# EXAMPLE ONLY' "$T/veryn.rb" || fail 'no example marker for a non-release base URL'
grep -q '^  version "0.0.0-example"$' "$T/veryn.rb" || fail 'wrong version line'
for target in aarch64-apple-darwin x86_64-apple-darwin aarch64-unknown-linux-gnu x86_64-unknown-linux-gnu; do
    archive=veryn-$tag-$target.tar.gz
    # Each sha256 line must directly follow the URL of its own archive.
    grep -A 1 "^      url \"$base/$tag/$archive\"\$" "$T/veryn.rb" |
        grep -q "^      sha256 \"$(sha256_of "$T/release/$archive")\"\$" ||
        fail "wrong url or sha256 for $target"
done

# The default base URL gives a formula without the example marker.
sh "$here/generate.sh" "$T/release" "$tag" >"$T/real.rb"
if grep -q 'EXAMPLE' "$T/real.rb"; then fail 'example marker on the release URL'; fi
grep -q 'url "https://github.com/RaunakGengiti2725/veryn./releases/download/' "$T/real.rb" ||
    fail 'default base URL missing'

# The committed example is what the generator writes today, apart from hashes.
hashes='s/[0-9a-f]\{64\}/HASH/'
[ "$(sed "$hashes" "$T/veryn.rb")" = "$(sed "$hashes" "$here/veryn.rb")" ] ||
    fail 'veryn.rb is stale: regenerate it (see packaging/README.md)'

# refuse TEXT ARGS...: generate.sh must fail and say TEXT.
refuse() {
    text=$1
    shift
    if out=$(sh "$here/generate.sh" "$@" 2>&1); then fail "accepted: $*"; fi
    case $out in *"$text"*) ;; *) fail "expected '$text', got: $out" ;; esac
}
refuse 'usage' "$T/release"
refuse 'tag must look like' "$T/release" 0.0.0
refuse 'tag must look like' "$T/release" 'v1.0.0"; system("id")'
refuse 'must start with https://' "$T/release" "$tag" http://example.invalid/dl
refuse 'not allowed' "$T/release" "$tag" 'https://example.invalid/"#{x}'
refuse 'missing' "$T/release" v1.2.3
echo damage >>"$T/release/veryn-$tag-x86_64-apple-darwin.tar.gz"
refuse 'does not match' "$T/release" "$tag" "$base"
rm "$T/release/veryn-$tag-x86_64-apple-darwin.tar.gz.sha256"
refuse 'missing veryn-v0.0.0-example-x86_64-apple-darwin.tar.gz.sha256' "$T/release" "$tag" "$base"

if command -v ruby >/dev/null 2>&1; then
    ruby -c "$T/veryn.rb" >/dev/null || fail 'generated formula is not valid Ruby'
    ruby -c "$here/veryn.rb" >/dev/null || fail 'veryn.rb is not valid Ruby'
    echo 'homebrew tests passed (ruby -c: ok; brew audit: not run)'
else
    echo 'homebrew tests passed (ruby not installed: syntax not checked; brew audit: not run)'
fi

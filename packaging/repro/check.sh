#!/bin/sh
# Reproducible-build check: build the release `veryn` binary twice from this
# checkout, in two different target directories, and compare SHA-256.
# This runs two full release builds.
#
#   check.sh
#
# Environment:
#   REPRO_DIR_A, REPRO_DIR_B  target directories (default: two new temp dirs,
#                             removed afterwards; directories you name are
#                             kept). They must be two different directories
#                             and must not hold a release binary yet.
#   REPRO_RUSTFLAGS           RUSTFLAGS for both builds (default: none, which is
#                             what the release workflow uses today)
#
# Exit status: 0 identical, 1 different, 2 usage or build error.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=/dev/null
. "$here/../lib.sh"

die() {
    printf 'repro: %s\n' "$1" >&2
    exit 2
}

# compare FILE_A FILE_B: print both hashes; return 1 with a hint when they differ.
compare() {
    [ -s "$1" ] || die "missing or empty: $1"
    [ -s "$2" ] || die "missing or empty: $2"
    hash_a=$(sha256_of "$1")
    hash_b=$(sha256_of "$2")
    printf 'a: %s  %s\nb: %s  %s\n' "$hash_a" "$1" "$hash_b" "$2"
    if [ "$hash_a" = "$hash_b" ]; then
        printf 'repro: identical\n'
        return 0
    fi
    printf 'repro: DIFFERENT\n'
    printf 'sizes: a=%s b=%s bytes\n' "$(wc -c <"$1" | tr -d ' ')" "$(wc -c <"$2" | tr -d ' ')"
    printf 'first difference: %s\n' "$(cmp "$1" "$2" 2>&1 || true)"
    printf 'differing bytes: %s\n' "$(cmp -l "$1" "$2" 2>/dev/null | wc -l | tr -d ' ')"
    return 1
}

# build TARGET_DIR: a clean environment with only what cargo, rustup and the
# C compiler need; no compiler cache and no incremental state shared between
# the two builds.
build() {
    env -i HOME="$HOME" PATH="$PATH" LC_ALL=C \
        CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" \
        RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}" \
        RUSTFLAGS="${REPRO_RUSTFLAGS:-}" RUSTC_WRAPPER='' CARGO_INCREMENTAL=0 \
        CARGO_TARGET_DIR="$1" \
        cargo "+$toolchain" build --release --locked -p veryn-cli --bin veryn --target "$host" ||
        die "build failed in $1"
}

# real_dir DIR: create DIR and print its path with symbolic links resolved.
real_dir() {
    mkdir -p "$1" || die "cannot create $1"
    (cd "$1" && pwd -P)
}

cd "$here/../.."
toolchain=$(sed -n 's/^channel *= *"\([0-9][0-9.]*\)"$/\1/p' rust-toolchain.toml)
[ -n "$toolchain" ] || die 'no pinned channel in rust-toolchain.toml'
host=$(rustc "+$toolchain" -vV | sed -n 's/^host: //p')
[ -n "$host" ] || die 'cannot read the host target from rustc'

made=
if [ -z "${REPRO_DIR_A:-}" ] || [ -z "${REPRO_DIR_B:-}" ]; then
    made=$(mktemp -d "${TMPDIR:-/tmp}/veryn-repro.XXXXXX")
    trap 'rm -rf "$made"' EXIT
    trap 'exit 2' INT TERM
fi
dir_a=$(real_dir "${REPRO_DIR_A:-$made/a}")
dir_b=$(real_dir "${REPRO_DIR_B:-$made/b}")
[ "$dir_a" != "$dir_b" ] || die 'the two target directories are the same directory'
bin=$host/release/veryn
# A binary that is already there could be compared without being built.
[ ! -e "$dir_a/$bin" ] || die "$dir_a already holds a release binary: use a fresh directory"
[ ! -e "$dir_b/$bin" ] || die "$dir_b already holds a release binary: use a fresh directory"

printf 'repro: toolchain %s, target %s, RUSTFLAGS "%s"\n' "$toolchain" "$host" "${REPRO_RUSTFLAGS:-}"
build "$dir_a"
build "$dir_b"
compare "$dir_a/$bin" "$dir_b/$bin"

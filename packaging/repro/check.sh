#!/bin/sh
# Reproducible-build check: build the release `veryn` binary twice from this
# checkout, in two different target directories, and compare SHA-256.
#
#   check.sh                 build twice and compare (two full release builds)
#   check.sh --compare A B   compare two existing files only
#   check.sh --self-test     test the comparison logic; needs no build
#
# Environment:
#   REPRO_DIR_A, REPRO_DIR_B  target directories (default: two new temp dirs,
#                             removed afterwards; directories you name are kept)
#   REPRO_RUSTFLAGS           RUSTFLAGS for both builds (default: none, which is
#                             what the release workflow uses today)
#
# Exit status: 0 identical, 1 different, 2 usage or build error.
set -eu

die() {
    printf 'repro: %s\n' "$1" >&2
    exit 2
}

sha256_of() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | cut -d ' ' -f 1
    elif command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$1" | cut -d ' ' -f 1
    else
        die 'need sha256sum or shasum'
    fi
}

# Prints both hashes; returns 1 with a hint when the files differ.
compare() {
    [ -f "$1" ] || die "not a file: $1"
    [ -f "$2" ] || die "not a file: $2"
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

self_test() {
    tmp=$(mktemp -d)
    trap 'rm -rf "$tmp"' EXIT
    printf 'same bytes\n' >"$tmp/a"
    printf 'same bytes\n' >"$tmp/b"
    printf 'same bytez\n' >"$tmp/c"
    compare "$tmp/a" "$tmp/b" >/dev/null || die 'self-test: identical files reported different'
    if out=$(compare "$tmp/a" "$tmp/c"); then
        die 'self-test: differing files reported identical'
    fi
    case $out in
    *DIFFERENT*'sizes: a=11 b=11'*'differing bytes: 1'*) ;;
    *) die "self-test: unexpected hint: $out" ;;
    esac
    if (compare "$tmp/a" "$tmp/missing") >/dev/null 2>&1; then
        die 'self-test: missing file accepted'
    fi
    printf 'repro: self-test passed\n'
}

build() {
    # A clean environment: only what cargo, rustup and the C compiler need.
    env -i HOME="$HOME" PATH="$PATH" LC_ALL=C \
        CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" \
        RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}" \
        RUSTFLAGS="${REPRO_RUSTFLAGS:-}" \
        CARGO_TARGET_DIR="$1" \
        cargo "+$toolchain" build --release --locked -p veryn-cli --bin veryn --target "$host" ||
        die "build failed in $1"
}

build_twice() {
    root=$(cd "$(dirname "$0")/../.." && pwd)
    cd "$root"
    toolchain=$(sed -n 's/^channel *= *"\([0-9][0-9.]*\)"$/\1/p' rust-toolchain.toml)
    [ -n "$toolchain" ] || die 'no pinned channel in rust-toolchain.toml'
    host=$(rustc "+$toolchain" -vV | sed -n 's/^host: //p')
    [ -n "$host" ] || die 'cannot read the host target from rustc'

    made=
    if [ -z "${REPRO_DIR_A:-}" ] || [ -z "${REPRO_DIR_B:-}" ]; then
        made=$(mktemp -d)
        trap 'rm -rf "$made"' EXIT
        trap 'exit 2' INT TERM
    fi
    dir_a=${REPRO_DIR_A:-$made/a}
    dir_b=${REPRO_DIR_B:-$made/b}
    [ "$dir_a" != "$dir_b" ] || die 'the two target directories must differ'

    printf 'repro: toolchain %s, target %s, RUSTFLAGS "%s"\n' "$toolchain" "$host" "${REPRO_RUSTFLAGS:-}"
    build "$dir_a"
    build "$dir_b"
    compare "$dir_a/$host/release/veryn" "$dir_b/$host/release/veryn"
}

case ${1:-} in
'') build_twice ;;
--self-test) self_test ;;
--compare)
    [ $# -eq 3 ] || die 'usage: check.sh --compare FILE_A FILE_B'
    compare "$2" "$3"
    ;;
*) die 'usage: check.sh [--self-test | --compare FILE_A FILE_B]' ;;
esac

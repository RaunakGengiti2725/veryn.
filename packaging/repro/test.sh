#!/bin/sh
# Offline test for check.sh: `cargo` and `rustc` are stand-ins, so nothing is
# built. The stand-in cargo writes the "binary" its mode file asks for.
#
#   sh packaging/repro/test.sh
set -eu

here=$(cd "$(dirname "$0")" && pwd)
check=${REPRO_CHECK:-$here/check.sh}
T=$(cd "$(mktemp -d)" && pwd -P) # check.sh prints resolved paths
trap 'rm -rf "$T"' EXIT

fail() {
    printf 'FAIL %s: %s\n  status: %s\n  output: %s\n' "$name" "$1" "$status" "$out" >&2
    exit 1
}

mkdir "$T/bin" "$T/tmp"
cat >"$T/bin/rustc" <<'EOF2'
#!/bin/sh
echo 'host: fake-host'
EOF2
# Modes: same (equal bytes), differ (one byte differs), empty (empty files),
# nothing (writes no file), fail2 (the second build fails).
cat >"$T/bin/cargo" <<'EOF2'
#!/bin/sh
dir=$(dirname "$0")
case " $* " in
*' build --release --locked -p veryn-cli --bin veryn --target fake-host '*) ;;
*) echo "fake cargo: unexpected arguments: $*" >&2; exit 9 ;;
esac
if [ "${RUSTC_WRAPPER-unset}" != '' ] || [ "${CARGO_INCREMENTAL:-}" != 0 ] || [ -n "${LEAK:-}" ]; then
    echo 'fake cargo: the environment is not clean' >&2
    exit 9
fi
printf '%s\n' "$CARGO_TARGET_DIR" >>"$dir/calls"
builds=$(grep -c '' "$dir/calls")
out=$CARGO_TARGET_DIR/fake-host/release
mkdir -p "$out"
case $(cat "$dir/mode") in
same) echo 'build 0' >"$out/veryn" ;;
differ) echo "build $builds" >"$out/veryn" ;;
empty) : >"$out/veryn" ;;
nothing) ;;
fail2) [ "$builds" -lt 2 ] || exit 101; echo 'build 0' >"$out/veryn" ;;
esac
EOF2
chmod 755 "$T/bin/rustc" "$T/bin/cargo"

# run MODE [VAR=value...]: run check.sh with the stand-ins first on PATH.
run() {
    echo "$1" >"$T/bin/mode"
    shift
    rm -f "$T/bin/calls"
    status=0
    out=$(env PATH="$T/bin:$PATH" TMPDIR="$T/tmp" LEAK=1 RUSTC_WRAPPER=sccache "$@" sh "$check" 2>&1) || status=$?
}

# expect NAME STATUS TEXT
expect() {
    name=$1
    [ "$status" -eq "$2" ] || fail "expected status $2"
    case $out in *"$3"*) ;; *) fail "expected message: $3" ;; esac
    [ -z "$(ls -A "$T/tmp")" ] || fail 'temp files left'
}

a=$T/a
b=$T/b
fresh() {
    rm -rf "$a" "$b"
}

fresh
run same REPRO_DIR_A="$a" REPRO_DIR_B="$b"
expect 'identical builds' 0 'repro: identical'
[ "$(cat "$T/bin/calls")" = "$a
$b" ] || fail "builds did not go to the two directories: $(cat "$T/bin/calls")"

fresh
run differ REPRO_DIR_A="$a" REPRO_DIR_B="$b"
expect 'differing builds' 1 'repro: DIFFERENT'
case $out in
*'sizes: a=8 b=8 bytes'*'first difference: '*' differ'*'differing bytes: 1'*) ;;
*) fail 'no hint about the difference' ;;
esac
case $out in *"a: "*"  $a/fake-host/release/veryn"*"b: "*"  $b/fake-host/release/veryn"*) ;; *) fail 'hashes not shown' ;; esac

run differ
expect 'differing builds in temp directories' 1 'repro: DIFFERENT'
run same
expect 'identical builds in temp directories' 0 'repro: identical'

fresh
run differ REPRO_RUSTFLAGS=--some-flag REPRO_DIR_A="$a" REPRO_DIR_B="$b"
expect 'flags are shown' 1 'RUSTFLAGS "--some-flag"'

# The same directory under another spelling is one directory, not two.
mkdir -p "$T/real"
ln -s "$T/real" "$T/link"
for same in "$T/real/" "$T/./real" "$T/link"; do
    rm -rf "$T/real/fake-host"
    run differ REPRO_DIR_A="$T/real" REPRO_DIR_B="$same"
    expect "same directory as $same" 2 'are the same directory'
    [ ! -e "$T/bin/calls" ] || fail 'built before refusing'
done

# A directory that already has a binary could pass without a build.
fresh
run same REPRO_DIR_A="$a" REPRO_DIR_B="$b"
for stale in A B; do
    run nothing REPRO_DIR_A="$T/new" REPRO_DIR_B="$T/new2" "REPRO_DIR_$stale=$a"
    expect "stale binary in directory $stale" 2 'already holds a release binary'
    [ ! -e "$T/bin/calls" ] || fail 'built before refusing'
done

fresh
run fail2 REPRO_DIR_A="$a" REPRO_DIR_B="$b"
expect 'second build fails' 2 "build failed in $b"
fresh
run nothing REPRO_DIR_A="$a" REPRO_DIR_B="$b"
expect 'build writes no binary' 2 'missing or empty'
fresh
run empty REPRO_DIR_A="$a" REPRO_DIR_B="$b"
expect 'empty binaries' 2 'missing or empty'

echo 'repro tests passed'

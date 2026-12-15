#!/bin/sh
# Offline tests for install.sh. No network: `curl`, `wget`, `uname` and `ldd`
# are small stand-ins on a private PATH, and "downloads" are copies from a
# local directory of fake release files. Runs install.sh under every one of
# sh, dash and bash that exists (or only the shells named as arguments).
#
#   sh packaging/install/test.sh [SHELL...]
set -eu

here=$(cd "$(dirname "$0")" && pwd)
script=$here/install.sh
tag=v9.9.9
linux=veryn-$tag-x86_64-unknown-linux-gnu.tar.gz
url=https://releases.test/dl

T=$(mktemp -d)
trap 'chmod -R u+w "$T" 2>/dev/null; rm -rf "$T"' EXIT
checks=0

fail() {
    printf 'FAIL [%s] %s: %s\n' "$shell" "$name" "$1" >&2
    printf '  status: %s\n  output: %s\n' "${status:-}" "${out:-}" >&2
    exit 1
}

# ---- private PATH ---------------------------------------------------------

# tools DIR NAME...: link real tools into DIR.
tools() {
    dir=$1
    shift
    mkdir -p "$dir"
    for tool in "$@"; do
        real=$(command -v "$tool") || continue
        ln -s "$real" "$dir/$tool"
    done
}

stub() {
    cat >"$1"
    chmod 755 "$1"
}

base_tools='tar gzip mktemp rm mkdir cp mv chmod cut grep cat sleep'
# shellcheck disable=SC2086 # the list is split on purpose
tools "$T/bin" $base_tools sha256sum shasum

# Fake uname: the tests choose the system, so they pass on any host.
stub "$T/bin/uname" <<'EOF'
#!/bin/sh
case $1 in
-s) printf '%s\n' "${FAKE_OS:-Linux}" ;;
-m) printf '%s\n' "${FAKE_ARCH:-x86_64}" ;;
esac
EOF

# Fake curl: refuses a call without the HTTPS restrictions, logs the URL and
# copies the file from $FAKE_RELEASES. FAKE_SIGNAL interrupts the installer
# in the middle of a download.
stub "$T/bin/curl" <<'EOF'
#!/bin/sh
case " $* " in
*' --proto =https --proto-redir =https --tlsv1.2 --fail '*) ;;
*) echo 'fake curl: HTTPS restrictions missing' >&2; exit 97 ;;
esac
while [ $# -gt 1 ]; do
    [ "$1" != --output ] || out=$2
    shift
done
printf '%s\n' "$1" >>"$FAKE_LOG"
file=$FAKE_RELEASES/${1#https://releases.test/dl/}
if [ -n "${FAKE_SIGNAL:-}" ]; then
    printf 'partial' >"$out"
    kill "-$FAKE_SIGNAL" "$PPID"
    sleep 1
    exit 0
fi
[ -f "$file" ] || { echo 'fake curl: (22) 404' >&2; exit 22; }
cp "$file" "$out"
EOF

# A PATH with wget instead of curl.
# shellcheck disable=SC2086
tools "$T/bin-wget" $base_tools sha256sum shasum
cp "$T/bin/uname" "$T/bin-wget/uname"
stub "$T/bin-wget/wget" <<'EOF'
#!/bin/sh
case " $* " in
*' --https-only --secure-protocol=TLSv1_2 '*) ;;
*) echo 'fake wget: HTTPS restrictions missing' >&2; exit 97 ;;
esac
for arg in "$@"; do
    case $arg in --output-document=*) out=${arg#--output-document=} ;; esac
    last=$arg
done
printf '%s\n' "$last" >>"$FAKE_LOG"
cp "$FAKE_RELEASES/${last#https://releases.test/dl/}" "$out"
EOF

# A PATH with no hashing tool, and one with neither curl nor wget.
# shellcheck disable=SC2086
tools "$T/bin-nohash" $base_tools
cp "$T/bin/uname" "$T/bin/curl" "$T/bin-nohash/"
# shellcheck disable=SC2086
tools "$T/bin-nofetch" $base_tools sha256sum shasum
cp "$T/bin/uname" "$T/bin-nofetch/"

# One hashing tool at a time, where the host has it.
for tool in sha256sum shasum; do
    command -v "$tool" >/dev/null 2>&1 || continue
    # shellcheck disable=SC2086
    tools "$T/bin-$tool" $base_tools "$tool"
    cp "$T/bin/uname" "$T/bin/curl" "$T/bin-$tool/"
done

# A musl system, as far as the installer can tell.
# shellcheck disable=SC2086
tools "$T/bin-musl" $base_tools sha256sum shasum
cp "$T/bin/uname" "$T/bin/curl" "$T/bin-musl/"
stub "$T/bin-musl/ldd" <<'EOF'
#!/bin/sh
echo 'musl libc (x86_64)' >&2
exit 1
EOF

# ---- fake release files ---------------------------------------------------

sha256_of() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | cut -d ' ' -f 1
    else
        shasum -a 256 "$1" | cut -d ' ' -f 1
    fi
}

# sums ARCHIVE_FILE: write the .sha256 file the release workflow would write.
sums() {
    printf '%s  %s\n' "$(sha256_of "$1")" "${1##*/}" >"$1.sha256"
}

payload=$T/payload
mkdir -p "$payload/docs" "$payload/sub"
printf '#!/bin/sh\necho fake veryn one\n' >"$payload/veryn"
chmod 755 "$payload/veryn"
echo mit >"$payload/LICENSE-MIT"
echo apache >"$payload/LICENSE-APACHE"
echo doc >"$payload/docs/install.md"
echo evil >"$payload/evil"
echo extra >"$payload/extra.sh"

# release DIR TAG: the four archives of one release, packed as the workflow does.
release() {
    mkdir -p "$1/$2"
    for triple in x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu \
        aarch64-apple-darwin x86_64-apple-darwin; do
        (cd "$payload" && tar -czf "$1/$2/veryn-$2-$triple.tar.gz" veryn LICENSE-APACHE LICENSE-MIT docs/install.md)
        sums "$1/$2/veryn-$2-$triple.tar.gz"
    done
}
release "$T/good" "$tag"

# variant NAME: a copy of the good release to damage; prints its Linux archive.
variant() {
    rm -rf "$T/$1"
    mkdir -p "$T/$1"
    cp -R "$T/good/$tag" "$T/$1/$tag"
    printf '%s\n' "$T/$1/$tag/$linux"
}

# ---- running and checking -------------------------------------------------

# run RELEASES [VAR=value...] [installer arguments...]
run() {
    releases=$T/$1
    shift
    rm -rf "$T/tmp" "$T/log"
    mkdir -p "$T/tmp" "$T/home"
    : >"$T/log"
    status=0
    out=$(env -i PATH="$T/bin" HOME="$T/home" TMPDIR="$T/tmp" \
        FAKE_RELEASES="$releases" FAKE_LOG="$T/log" VERYN_INSTALL_BASE_URL="$url" \
        VERYN_VERSION="$tag" SCRIPT="$script" "$@" 2>&1) || status=$?
}

# expect NAME STATUS TEXT: status and message match and no temp files remain.
expect() {
    name=$1
    checks=$((checks + 1))
    [ "$status" -eq "$2" ] || fail "expected status $2"
    case $out in *"$3"*) ;; *) fail "expected message: $3" ;; esac
    [ -z "$(ls -A "$T/tmp")" ] || fail "temp files left: $(ls -A "$T/tmp")"
}

# refused NAME STATUS TEXT: as expect, and nothing was installed.
refused() {
    expect "$@"
    [ ! -e "$T/home/.local" ] || fail 'something was installed'
}

# installed NAME FILE TEXT: FILE is the executable binary containing TEXT.
installed() {
    expect "$1" 0 "installed $2"
    [ -x "$2" ] || fail "$2 is not executable"
    grep -q "$3" "$2" || fail "$2 has the wrong content"
    [ "$(ls -A "${2%/*}")" = veryn ] || fail "extra files next to the binary: $(ls -A "${2%/*}")"
}

suite() {
    bin=$T/home/.local/bin/veryn
    rm -rf "$T/home"

    # -- installs that must work --
    run good "$shell" "$script"
    installed 'good install' "$bin" 'fake veryn one'
    case $out in *'checksum ok: '*) ;; *) fail 'no checksum line' ;; esac
    [ "$(cat "$T/log")" = "$url/$tag/$linux
$url/$tag/$linux.sha256" ] || fail "unexpected downloads: $(cat "$T/log")"

    # A newer release replaces the old binary; a refused one leaves it alone.
    printf '#!/bin/sh\necho fake veryn two\n' >"$payload/veryn"
    release "$T/newer" v9.9.10
    printf '#!/bin/sh\necho fake veryn one\n' >"$payload/veryn"
    run newer "$shell" "$script" --version v9.9.10
    installed 're-install over an existing binary' "$bin" 'fake veryn two'
    echo damage >>"$(variant mismatch)"
    run mismatch "$shell" "$script"
    expect 'failed re-install' 5 'checksum mismatch'
    grep -q 'fake veryn two' "$bin" || fail 'the old binary was changed'
    rm -rf "$T/home"

    run good "$shell" "$script" --prefix "$T/home/my tools"
    installed 'prefix with a space' "$T/home/my tools/veryn" 'fake veryn one'
    rm -rf "$T/home"
    run good VERYN_INSTALL_DIR="$T/home/opt" "$shell" "$script"
    installed 'prefix from the environment' "$T/home/opt/veryn" 'fake veryn one'
    rm -rf "$T/home"
    run good PATH="$T/bin-wget" "$shell" "$script"
    installed 'download with wget' "$bin" 'fake veryn one'
    rm -rf "$T/home"
    for tool in sha256sum shasum; do
        [ -d "$T/bin-$tool" ] || continue
        run good PATH="$T/bin-$tool" "$shell" "$script"
        installed "hash with $tool only" "$bin" 'fake veryn one'
        rm -rf "$T/home"
    done
    for system in 'Linux aarch64 aarch64-unknown-linux-gnu' 'Linux amd64 x86_64-unknown-linux-gnu' \
        'Darwin arm64 aarch64-apple-darwin' 'Darwin x86_64 x86_64-apple-darwin'; do
        triple=${system##* }
        os=${system%% *}
        arch=${system#* }
        run good FAKE_OS="$os" FAKE_ARCH="${arch% *}" "$shell" "$script"
        installed "target for $system" "$bin" 'fake veryn one'
        grep -q -- "-$triple.tar.gz\$" "$T/log" || fail "wrong archive: $(cat "$T/log")"
        rm -rf "$T/home"
    done

    # -- checksum failures --
    run mismatch "$shell" "$script"
    refused 'checksum mismatch' 5 'checksum mismatch'
    rm "$(variant nosums).sha256"
    run nosums "$shell" "$script"
    refused 'missing checksums file' 4 "cannot download $linux.sha256"
    rm "$(variant noarchive)"
    run noarchive "$shell" "$script"
    refused 'missing archive' 4 "cannot download $linux"
    f=$(variant noentry)
    printf '%s  %s\n' "$(sha256_of "$f")" other.tar.gz >"$f.sha256"
    run noentry "$shell" "$script"
    refused 'missing entry' 5 'is not listed'
    f=$(variant empty)
    : >"$f.sha256"
    run empty "$shell" "$script"
    refused 'empty checksums file' 5 'is not listed'
    f=$(variant twice)
    cat "$f.sha256" "$f.sha256" >"$T/twice.sums"
    cp "$T/twice.sums" "$f.sha256"
    run twice "$shell" "$script"
    refused 'duplicated entry' 5 'more than once'
    good_hash=$(sha256_of "$T/good/$tag/$linux")
    n=0
    for line in "$good_hash $linux" "${good_hash%?}  $linux" "${good_hash%?}G  $linux" \
        "$(printf '%s' "$good_hash" | tr a-f A-F)  $linux" "$good_hash  " "$good_hash" \
        "SHA256 ($linux) = $good_hash" "$(printf '%s  %s\r' "$good_hash" "$linux")"; do
        n=$((n + 1))
        f=$(variant "bad$n")
        printf '%s\n' "$line" >"$f.sha256"
        run "bad$n" "$shell" "$script"
        refused "malformed entry $n" 5 'malformed line'
    done
    f=$(variant junk)
    echo 'not a checksum line' >>"$f.sha256"
    run junk "$shell" "$script"
    refused 'good entry plus a malformed line' 5 'malformed line'

    # -- archive failures --
    f=$(variant cut)
    dd if="$T/good/$tag/$linux" of="$f" bs=100 count=1 2>/dev/null
    run cut "$shell" "$script"
    refused 'truncated archive' 5 'checksum mismatch'
    sums "$f"
    run cut "$shell" "$script"
    refused 'truncated archive with a matching checksum' 5 'cannot be read'
    f=$(variant dotdot)
    (cd "$payload/sub" && tar -P -czf "$f" ../evil -C "$payload" veryn)
    sums "$f"
    run dotdot "$shell" "$script"
    refused 'archive entry with ../' 5 'unsafe path in archive: ../evil'
    f=$(variant absolute)
    (cd "$payload" && tar -P -czf "$f" veryn "$payload/evil")
    sums "$f"
    run absolute "$shell" "$script"
    refused 'archive entry with an absolute path' 5 'unsafe path in archive: /'
    f=$(variant extra)
    (cd "$payload" && tar -czf "$f" veryn LICENSE-MIT extra.sh)
    sums "$f"
    run extra "$shell" "$script"
    refused 'archive with an extra file' 5 'unexpected file in archive: extra.sh'
    f=$(variant nobinary)
    (cd "$payload" && tar -czf "$f" LICENSE-MIT docs/install.md)
    sums "$f"
    run nobinary "$shell" "$script"
    refused 'archive without the binary' 5 'exactly one veryn binary'
    f=$(variant link)
    mkdir -p "$T/linkpayload"
    ln -sf /bin/sh "$T/linkpayload/veryn"
    (cd "$T/linkpayload" && tar -czf "$f" veryn)
    sums "$f"
    run link "$shell" "$script"
    refused 'binary is a symbolic link' 5 'not a regular file'

    # -- unsupported systems and missing tools --
    run good FAKE_OS=Plan9 "$shell" "$script"
    refused 'unsupported operating system' 3 'unsupported operating system: Plan9'
    run good FAKE_ARCH=riscv64 "$shell" "$script"
    refused 'unsupported processor' 3 'unsupported processor: riscv64'
    run good PATH="$T/bin-musl" "$shell" "$script"
    refused 'musl Linux' 3 'musl Linux is not supported'
    run good PATH="$T/bin-nohash" "$shell" "$script"
    refused 'no hashing tool' 3 'need sha256sum or shasum'
    [ ! -s "$T/log" ] || fail 'downloaded without a hashing tool'
    run good PATH="$T/bin-nofetch" "$shell" "$script"
    refused 'no download tool' 3 'need curl or wget'

    # -- bad input: nothing is downloaded --
    # shellcheck disable=SC2016 # the $(id) must stay literal
    for bad in http://releases.test/dl file:///tmp/dl releases.test/dl 'https://' \
        'https://releases.test/dl?x=$(id)' 'https://releases.test/d l'; do
        run good VERYN_INSTALL_BASE_URL="$bad" "$shell" "$script"
        refused "base URL $bad" 2 'base URL'
        [ ! -s "$T/log" ] || fail 'downloaded from a refused base URL'
    done
    for bad in 9.9.9 v9.9 v9.9.9.9 v9.9.9/../x 'v9.9.9 x' 'v9.9.9;id' v9.9.9- latest "$(printf 'v9.9.9\nv1.0.0')"; do
        run good "$shell" "$script" --version "$bad"
        refused "version $bad" 2 'the version must look like v1.2.3'
        [ ! -s "$T/log" ] || fail 'downloaded for a refused version'
    done
    run good VERYN_VERSION= "$shell" "$script"
    refused 'no version' 2 'no version given'
    run good "$shell" "$script" --frobnicate
    refused 'unknown argument' 2 'unknown argument: --frobnicate'
    run good "$shell" "$script" --prefix
    refused 'option without a value' 2 '--prefix needs a value'
    run good "$shell" "$script" --prefix relative/dir
    refused 'relative prefix' 2 'absolute path'

    # -- destination cannot be written --
    mkdir -p "$T/readonly"
    chmod 555 "$T/readonly"
    if [ -w "$T/readonly" ]; then
        printf 'skip [%s] prefix not writable: running as root\n' "$shell"
    else
        run good "$shell" "$script" --prefix "$T/readonly"
        refused 'prefix not writable' 6 "cannot write to $T/readonly"
        [ -z "$(ls -A "$T/readonly")" ] || fail 'files left in the prefix'
        run good "$shell" "$script" --prefix "$T/readonly/sub"
        refused 'prefix cannot be created' 6 "cannot create $T/readonly/sub"
    fi
    run good "$shell" "$script" --prefix "$T/payload/veryn"
    refused 'prefix is a file' 6 'cannot create'

    # -- interrupted in the middle of a download --
    run good FAKE_SIGNAL=TERM "$shell" "$script"
    refused 'interrupted by TERM' 143 "downloading $linux"
    run good FAKE_SIGNAL=INT "$shell" "$script"
    refused 'interrupted by INT' 130 "downloading $linux"
    run good FAKE_SIGNAL=HUP "$shell" "$script"
    refused 'interrupted by HUP' 143 "downloading $linux"

    # -- a script cut off at any line does nothing --
    total=$(grep -c '' "$script")
    n=1
    while [ "$n" -lt "$total" ]; do
        head -n "$n" "$script" >"$T/partial.sh"
        run good "$shell" "$T/partial.sh"
        name="script cut after line $n"
        [ ! -s "$T/log" ] || fail 'a cut-off script downloaded something'
        [ ! -e "$T/home/.local" ] || fail 'a cut-off script installed something'
        [ -z "$(ls -A "$T/tmp")" ] || fail 'a cut-off script left temp files'
        n=$((n + 1))
    done
    checks=$((checks + 1))
}

[ $# -gt 0 ] || set -- sh dash bash
ran=
for candidate in "$@"; do
    shell=$(command -v "$candidate") || {
        printf 'skip %s: not installed\n' "$candidate"
        continue
    }
    name=setup
    suite
    ran="$ran $candidate"
done
[ -n "$ran" ] || {
    echo 'no shell to test with' >&2
    exit 1
}
printf 'install tests passed:%s (%s checks)\n' "$ran" "$checks"

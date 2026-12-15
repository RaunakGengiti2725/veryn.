#!/bin/sh
# Offline tests for install.sh. No network: `curl`, `uname` and `ldd` are
# small stand-ins on a private PATH, and "downloads" are copies from a local
# directory of fake release files. Runs install.sh under every one of sh,
# dash, bash, ksh and zsh (in sh mode) that exists, or only the shells named
# as arguments.
#
#   sh packaging/install/test.sh [SHELL...]
set -eu

here=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=/dev/null
. "$here/../lib.sh"
script=${INSTALL_SCRIPT:-$here/install.sh}
tag=v9.9.9
linux=veryn-$tag-x86_64-unknown-linux-gnu.tar.gz
url=https://releases.test/dl

T=$(mktemp -d)
trap 'chmod -R u+w "$T" 2>/dev/null; rm -rf "$T"' EXIT
checks=0

fail() {
    printf 'FAIL [%s] %s: %s\n' "$candidate" "$name" "$1" >&2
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

base_tools='tar gzip mktemp rm mkdir cp mv chmod cut grep ln'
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
    exit 0
fi
[ -f "$file" ] || { echo 'fake curl: (22) 404' >&2; exit 22; }
cp "$file" "$out"
EOF

# variant_path NAME [EXTRA_TOOL...]: a copy of the private PATH with fewer or
# other tools.
variant_path() {
    dir=$T/bin-$1
    shift
    # shellcheck disable=SC2086
    tools "$dir" $base_tools "$@"
    cp "$T/bin/uname" "$T/bin/curl" "$dir/"
}
variant_path nohash
variant_path nocurl sha256sum shasum
rm "$T/bin-nocurl/curl"
for tool in sha256sum shasum; do
    command -v "$tool" >/dev/null 2>&1 || continue
    variant_path "$tool" "$tool"
done
# A musl system, as far as the installer can tell.
variant_path musl sha256sum shasum
stub "$T/bin-musl/ldd" <<'EOF'
#!/bin/sh
echo 'musl libc (x86_64)' >&2
exit 1
EOF
# A system where the final rename fails.
variant_path nomv sha256sum shasum
rm "$T/bin-nomv/mv"
stub "$T/bin-nomv/mv" <<'EOF'
#!/bin/sh
exit 1
EOF
# A hashing tool that prints something that is not a SHA-256.
variant_path badhash
stub "$T/bin-badhash/sha256sum" <<'EOF'
#!/bin/sh
echo 'd41d8cd98f00b204e9800998ecf8427e  file'
EOF

# Run the installer for the test tag. `exec` keeps the process id, so
# ins-plant knows the id the installer will run under.
stub "$T/ins" <<'EOF'
#!/bin/sh
exec "$TEST_SHELL" "$SCRIPT" --version v9.9.9 "$@"
EOF
stub "$T/ins-plant" <<'EOF'
#!/bin/sh
ln -s "$VICTIM" "$PLANT_DIR/.veryn.$$.tmp"
exec "$TEST_SHELL" "$SCRIPT" --version v9.9.9 "$@"
EOF

# ---- fake release files ---------------------------------------------------

# sums ARCHIVE_FILE: write the .sha256 file the release workflow would write.
sums() {
    printf '%s  %s\n' "$(sha256_of "$1")" "${1##*/}" >"$1.sha256"
}

payload=$T/payload
mkdir -p "$payload/docs" "$payload/sub" "$T/second" "$T/dirpayload/veryn" "$T/linkpayload"
printf '#!/bin/sh\necho fake veryn one\n' >"$payload/veryn"
chmod 755 "$payload/veryn"
echo mit >"$payload/LICENSE-MIT"
echo apache >"$payload/LICENSE-APACHE"
echo doc >"$payload/docs/install.md"
echo extra >"$payload/extra.sh"
echo deep >"$payload/sub/deep"
echo second >"$T/second/veryn"
echo inside >"$T/dirpayload/veryn/file"
ln -s /bin/sh "$T/linkpayload/veryn"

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
    rm -rf "${T:?}/$1"
    mkdir -p "$T/$1"
    cp -R "$T/good/$tag" "$T/$1/$tag"
    printf '%s\n' "$T/$1/$tag/$linux"
}

# repack NAME TAR_ARGUMENTS...: a release whose Linux archive holds exactly
# what the tar arguments name, with a matching checksum.
repack() {
    f=$(variant "$1")
    shift
    tar -czf "$f" "$@"
    sums "$f"
}

# ---- running and checking -------------------------------------------------

# run RELEASES [VAR=value...] COMMAND...
run() {
    releases=$T/$1
    shift
    rm -rf "$T/tmp" "$T/log"
    mkdir -p "$T/tmp" "$T/home"
    : >"$T/log"
    status=0
    out=$(env -i PATH="$T/bin" HOME="$T/home" TMPDIR="$T/tmp" \
        FAKE_RELEASES="$releases" FAKE_LOG="$T/log" VERYN_INSTALL_BASE_URL="$url" \
        TEST_SHELL="$shell" SCRIPT="$script" "$@" 2>&1) || status=$?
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

mode_of() {
    # shellcheck disable=SC2012 # one named file; there is no portable stat
    ls -ld "$1" | cut -c 1-10
}

# installed NAME FILE TEXT: FILE is the only file in its directory, a regular
# file with mode 0755, and contains TEXT.
installed() {
    expect "$1" 0 "installed $2"
    if [ ! -f "$2" ] || [ -L "$2" ]; then fail "$2 is not a regular file"; fi
    [ "$(mode_of "$2")" = -rwxr-xr-x ] || fail "$2 has mode $(mode_of "$2")"
    grep -q "$3" "$2" || fail "$2 has the wrong content"
    [ "$(ls -A "${2%/*}")" = veryn ] || fail "extra files next to the binary: $(ls -A "${2%/*}")"
}

# can_trap SIGNAL: false when the signal was ignored before this test started
# (nohup, some job runners); a shell cannot trap such a signal.
can_trap() {
    probe=0
    env -i PATH="$T/bin" "$shell" -c "trap 'exit 7' $1; kill -$1 \$\$; exit 0" || probe=$?
    [ "$probe" -eq 7 ]
}

suite() {
    bin=$T/home/.local/bin/veryn
    rm -rf "$T/home"

    # -- installs that must work --
    run good "$T/ins"
    installed 'good install' "$bin" 'fake veryn one'
    case $out in *'checksum ok: '*) ;; *) fail 'no checksum line' ;; esac
    case $out in *"from $url/$tag"*) ;; *) fail 'the download location is not shown' ;; esac
    [ "$(cat "$T/log")" = "$url/$tag/$linux
$url/$tag/$linux.sha256" ] || fail "unexpected downloads: $(cat "$T/log")"

    # A newer release replaces the old binary; a refused one leaves it alone.
    printf '#!/bin/sh\necho fake veryn two\n' >"$payload/veryn"
    release "$T/newer" v9.9.10
    printf '#!/bin/sh\necho fake veryn one\n' >"$payload/veryn"
    run newer "$T/ins" --version v9.9.10
    installed 're-install over an existing binary' "$bin" 'fake veryn two'
    echo damage >>"$(variant mismatch)"
    run mismatch "$T/ins"
    expect 'failed re-install' 5 'checksum mismatch'
    grep -q 'fake veryn two' "$bin" || fail 'the old binary was changed'
    rm -rf "$T/home"

    run good "$T/ins" --prefix "$T/home/my tools"
    installed 'prefix with a space' "$T/home/my tools/veryn" 'fake veryn one'
    rm -rf "$T/home"
    for tool in sha256sum shasum; do
        [ -d "$T/bin-$tool" ] || continue
        run good PATH="$T/bin-$tool" "$T/ins"
        installed "hash with $tool only" "$bin" 'fake veryn one'
        rm -rf "$T/home"
    done
    for system in 'Linux aarch64 aarch64-unknown-linux-gnu' 'Linux amd64 x86_64-unknown-linux-gnu' \
        'Darwin arm64 aarch64-apple-darwin' 'Darwin x86_64 x86_64-apple-darwin'; do
        triple=${system##* }
        os=${system%% *}
        arch=${system#* }
        run good FAKE_OS="$os" FAKE_ARCH="${arch% *}" "$T/ins"
        installed "target for $system" "$bin" 'fake veryn one'
        grep -q -- "-$triple.tar.gz\$" "$T/log" || fail "wrong archive: $(cat "$T/log")"
        rm -rf "$T/home"
    done

    # The binary is installed 0755 whatever mode the archive gives it.
    for mode in 644 6755; do
        chmod "$mode" "$payload/veryn"
        repack "mode$mode" -C "$payload" veryn
        chmod 755 "$payload/veryn"
        run "mode$mode" "$T/ins"
        installed "archive mode $mode" "$bin" 'fake veryn one'
        rm -rf "$T/home"
    done
    # New directories are not group or world writable under a loose umask.
    old_umask=$(umask)
    umask 000
    run good "$T/ins" --prefix "$T/home/new/dir"
    umask "$old_umask"
    installed 'umask 000' "$T/home/new/dir/veryn" 'fake veryn one'
    [ "$(mode_of "$T/home/new")$(mode_of "$T/home/new/dir")" = drwxr-xr-xdrwxr-xr-x ] ||
        fail "loose directory modes: $(mode_of "$T/home/new") $(mode_of "$T/home/new/dir")"
    rm -rf "$T/home"
    # Only `veryn` is unpacked; other members never reach the disk.
    repack others -C "$payload" veryn LICENSE-MIT extra.sh sub/deep
    run others "$T/ins"
    installed 'archive with other members' "$bin" 'fake veryn one'
    rm -rf "$T/home"
    # The environment cannot choose the version or the prefix.
    run good VERYN_VERSION=v9.9.10 VERYN_INSTALL_DIR="$T/home/env" "$T/ins"
    installed 'environment forms are ignored' "$bin" 'fake veryn one'
    [ ! -e "$T/home/env" ] || fail 'VERYN_INSTALL_DIR was used'
    rm -rf "$T/home"

    # -- destination attacks --
    # A link planted at the old, predictable staging name must not be followed.
    mkdir -p "$T/home/shared"
    echo victim >"$T/victim"
    run good VICTIM="$T/victim" PLANT_DIR="$T/home/shared" "$T/ins-plant" --prefix "$T/home/shared"
    expect 'planted staging link' 0 'installed'
    [ "$(cat "$T/victim")" = victim ] || fail 'the victim file was overwritten'
    if [ -L "$T/home/shared/veryn" ]; then fail 'the installed binary is a symbolic link'; fi
    rm -rf "$T/home"
    mkdir -p "$T/home/d/veryn"
    run good "$T/ins" --prefix "$T/home/d"
    expect 'destination is a directory' 6 "$T/home/d/veryn is a directory"
    [ -z "$(ls -A "$T/home/d/veryn")" ] || fail 'the binary was put inside the directory'
    [ "$(ls -A "$T/home/d")" = veryn ] || fail 'files left in the prefix'
    rm -rf "$T/home"
    mkdir -p "$T/home/d"
    echo old >"$T/victim"
    ln -s "$T/victim" "$T/home/d/veryn"
    run good "$T/ins" --prefix "$T/home/d"
    installed 'destination is a symbolic link' "$T/home/d/veryn" 'fake veryn one'
    [ "$(cat "$T/victim")" = old ] || fail 'the link target was overwritten'
    rm -rf "$T/home"
    run good PATH="$T/bin-nomv" "$T/ins" --prefix "$T/home/d"
    expect 'rename fails' 6 "cannot write $T/home/d/veryn"
    [ -z "$(ls -A "$T/home/d")" ] || fail "files left in the prefix: $(ls -A "$T/home/d")"
    rm -rf "$T/home"

    # -- checksum failures --
    run mismatch "$T/ins"
    refused 'checksum mismatch' 5 'checksum mismatch'
    rm "$(variant nosums).sha256"
    run nosums "$T/ins"
    refused 'missing checksums file' 4 "cannot download $linux.sha256"
    rm "$(variant noarchive)"
    run noarchive "$T/ins"
    refused 'missing archive' 4 "cannot download $linux"
    f=$(variant noentry)
    printf '%s  %s\n' "$(sha256_of "$f")" other.tar.gz >"$f.sha256"
    run noentry "$T/ins"
    refused 'missing entry' 5 'is not listed'
    f=$(variant empty)
    : >"$f.sha256"
    run empty "$T/ins"
    refused 'empty checksums file' 5 'is not listed'
    f=$(variant twice)
    cat "$f.sha256" "$f.sha256" >"$T/twice.sums"
    cp "$T/twice.sums" "$f.sha256"
    run twice "$T/ins"
    refused 'duplicated entry' 5 'more than once'
    good_hash=$(sha256_of "$T/good/$tag/$linux")
    n=0
    for line in "$good_hash $linux" "${good_hash%?}  $linux" "${good_hash%?}G  $linux" \
        "$(printf '%s' "$good_hash" | tr a-f A-F)  $linux" "$good_hash  " "$good_hash" \
        "SHA256 ($linux) = $good_hash" "$(printf '%s  %s\r' "$good_hash" "$linux")"; do
        n=$((n + 1))
        f=$(variant "bad$n")
        printf '%s\n' "$line" >"$f.sha256"
        run "bad$n" "$T/ins"
        refused "malformed entry $n" 5 'malformed line'
    done
    f=$(variant junk)
    echo 'not a checksum line' >>"$f.sha256"
    run junk "$T/ins"
    refused 'good entry plus a malformed line' 5 'malformed line'
    run good PATH="$T/bin-badhash" "$T/ins"
    refused 'hashing tool prints no SHA-256' 5 'cannot compute the SHA-256'

    # -- archive failures --
    f=$(variant cut)
    dd if="$T/good/$tag/$linux" of="$f" bs=100 count=1 2>/dev/null
    run cut "$T/ins"
    refused 'truncated archive' 5 'checksum mismatch'
    sums "$f"
    run cut "$T/ins"
    refused 'truncated archive with a matching checksum' 5 'cannot be read'
    repack nobinary -C "$payload" LICENSE-MIT docs/install.md
    run nobinary "$T/ins"
    refused 'archive without the binary' 5 'exactly one veryn binary'
    repack two -C "$payload" veryn -C "$T/second" veryn
    run two "$T/ins"
    refused 'archive with two veryn members' 5 'exactly one veryn binary'
    repack dir -C "$T/dirpayload" veryn
    run dir "$T/ins"
    refused 'veryn is a directory in the archive' 5 'exactly one veryn binary'
    repack link -C "$T/linkpayload" veryn
    run link "$T/ins"
    refused 'binary is a symbolic link' 5 'not a regular file'

    # -- unsupported systems and missing tools --
    run good FAKE_OS=Plan9 "$T/ins"
    refused 'unsupported operating system' 3 'unsupported operating system: Plan9'
    run good FAKE_ARCH=riscv64 "$T/ins"
    refused 'unsupported processor' 3 'unsupported processor: riscv64'
    run good PATH="$T/bin-musl" "$T/ins"
    refused 'musl Linux' 3 'musl Linux is not supported'
    run good PATH="$T/bin-nohash" "$T/ins"
    refused 'no hashing tool' 3 'need sha256sum or shasum'
    [ ! -s "$T/log" ] || fail 'downloaded without a hashing tool'
    run good PATH="$T/bin-nocurl" "$T/ins"
    refused 'no curl' 3 'need curl to download'

    # -- bad input: nothing is downloaded --
    # shellcheck disable=SC2016 # the $(id) must stay literal
    for bad in http://releases.test/dl file:///tmp/dl releases.test/dl 'https://' \
        'https://releases.test/dl?x=$(id)' 'https://releases.test/d l'; do
        run good VERYN_INSTALL_BASE_URL="$bad" "$T/ins"
        refused "base URL $bad" 2 'base URL'
        [ ! -s "$T/log" ] || fail 'downloaded from a refused base URL'
    done
    for bad in 9.9.9 v9.9 v9.9.9.9 v9.9.9/../x 'v9.9.9 x' 'v9.9.9;id' v9.9.9- v09.9.9 v9.9.09 \
        latest "$(printf 'v9.9.9\nv1.0.0')" v9.9.9-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa; do
        run good "$T/ins" --version "$bad"
        refused "version $bad" 2 'the version must look like v1.2.3'
        [ ! -s "$T/log" ] || fail 'downloaded for a refused version'
    done
    run good "$shell" "$script"
    refused 'no version' 2 'no version given'
    run good VERYN_VERSION="$tag" "$shell" "$script"
    refused 'version only in the environment' 2 'no version given'
    run good "$T/ins" --frobnicate
    refused 'unknown argument' 2 'unknown argument: --frobnicate'
    run good "$T/ins" --prefix
    refused 'option without a value' 2 '--prefix needs a value'
    run good "$T/ins" --prefix ''
    refused 'empty prefix' 2 '--prefix needs a value'
    run good "$T/ins" --prefix relative/dir
    refused 'relative prefix' 2 'absolute path'
    run good HOME= "$T/ins"
    refused 'no HOME and no prefix' 2 'HOME is not set'

    # -- destination cannot be written --
    mkdir -p "$T/readonly"
    chmod 555 "$T/readonly"
    if [ -w "$T/readonly" ]; then
        printf 'skip [%s] prefix not writable: running as root\n' "$candidate"
    else
        run good "$T/ins" --prefix "$T/readonly"
        refused 'prefix not writable' 6 "cannot write to $T/readonly"
        [ -z "$(ls -A "$T/readonly")" ] || fail 'files left in the prefix'
        run good "$T/ins" --prefix "$T/readonly/sub"
        refused 'prefix cannot be created' 6 "cannot create $T/readonly/sub"
    fi
    run good "$T/ins" --prefix "$T/payload/veryn"
    refused 'prefix is a file' 6 'cannot create'

    # -- interrupted in the middle of a download --
    for signal in 'TERM 143' 'INT 130' 'HUP 143'; do
        if can_trap "${signal% *}"; then
            run good FAKE_SIGNAL="${signal% *}" "$T/ins"
            refused "interrupted by ${signal% *}" "${signal#* }" "downloading $linux"
        else
            printf 'skip [%s] interrupted by %s: the signal is ignored here\n' "$candidate" "${signal% *}"
        fi
    done

    # -- a script cut off at any byte runs nothing --
    name='cut-off script'
    run good VERYN_VERSION="$tag" VERYN_INSTALL_DIR="$T/home/env" CUTS="$T/cuts" LAST="$last_cut" \
        PX="$T/home/px" "$shell" "$T/sweep.sh"
    [ "$status" -eq 0 ] || fail 'a cut-off script did something'
    # The same for the last cuts when the script arrives on standard input
    # and when it is run as a file.
    n=$((last_cut - 40))
    while [ "$n" -le "$last_cut" ]; do
        run good VERYN_VERSION="$tag" "$shell" -s -- --version "$tag" <"$T/cuts/$n"
        refused "script on standard input cut after byte $n" "$status" ''
        [ ! -s "$T/log" ] || fail 'a cut-off script downloaded something'
        run good VERYN_VERSION="$tag" "$shell" "$T/cuts/$n" --version "$tag"
        refused "script file cut after byte $n" "$status" ''
        [ ! -s "$T/log" ] || fail 'a cut-off script downloaded something'
        n=$((n + 1))
    done
}

# Every proper prefix of the script, one file per length. The longest cut
# drops the last two bytes: dropping only the final newline changes nothing.
mkdir "$T/cuts"
last_cut=$(LC_ALL=C awk -v dir="$T/cuts" '
    { text = text $0 "\n" }
    END {
        last = length(text) - 2
        for (i = 1; i <= last; i++) {
            file = dir "/" i
            printf "%s", substr(text, 1, i) >file
            close(file)
        }
        print last
    }' "$script")
# Runs inside the shell under test: source each cut in a subshell (a fork is
# much cheaper than a new process), as if the script had been run with these
# arguments, and stop at the first cut that starts the installer, downloads
# or installs.
cat >"$T/sweep.sh" <<'EOF'
cut_run() {
    if [ -n "${KSH_VERSION:-}" ]; then
        # ksh93 runs ( ... ) inside its own process, and a syntax error in
        # the sourced cut breaks the parser of this script: start a new ksh.
        "$TEST_SHELL" "$CUTS/$n" --version v9.9.9 --prefix "$PX" 2>&1 </dev/null
    else
        (set -- --version v9.9.9 --prefix "$PX" && . "$CUTS/$n") 2>&1 </dev/null
    fi
}
n=1
while [ "$n" -le "$LAST" ]; do
    out=$(cut_run)
    case $out in
    *'install: error: no version'* | *'install: downloading'*)
        echo "cut after byte $n: the installer started"
        exit 1
        ;;
    esac
    if [ -s "$FAKE_LOG" ] || [ -e "$HOME/.local" ] || [ -e "$HOME/env" ] || [ -e "$PX" ]; then
        echo "cut after byte $n: downloaded or installed"
        exit 1
    fi
    n=$((n + 1))
done
set -- "$TMPDIR"/*
if [ -e "$1" ]; then
    echo 'temp files left'
    exit 1
fi
EOF

[ $# -gt 0 ] || set -- sh dash bash ksh zsh
ran=
for candidate in "$@"; do
    shell=$(command -v "$candidate") || {
        printf 'skip %s: not installed\n' "$candidate"
        continue
    }
    if [ "$candidate" = zsh ]; then
        printf '#!/bin/sh\nexec "%s" --emulate sh "$@"\n' "$shell" | stub "$T/zsh-as-sh"
        shell=$T/zsh-as-sh
    fi
    name=setup
    suite
    ran="$ran $candidate"
done
[ -n "$ran" ] || {
    echo 'no shell to test with' >&2
    exit 1
}
printf 'install tests passed:%s (%s checks, %s cut-off scripts per shell)\n' "$ran" "$checks" "$last_cut"

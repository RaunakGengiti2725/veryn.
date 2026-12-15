#!/bin/sh
# Install a released `veryn` binary after checking its SHA-256.
#
#   install.sh --version v1.2.3 [--prefix DIR]
#
# Options (each also has an environment variable; the option wins):
#   --version TAG   release tag to install, required      (VERYN_VERSION)
#   --prefix DIR    directory for the binary, default $HOME/.local/bin
#                                                         (VERYN_INSTALL_DIR)
#   VERYN_INSTALL_BASE_URL  download from another https:// location that has the
#                           same layout as the release page (a mirror). The
#                           checksum is checked in exactly the same way.
#
# The script never uses sudo and never edits shell profiles.
#
# Exit status: 0 installed, 2 bad usage, 3 unsupported system or missing tool,
# 4 download failed, 5 verification failed, 6 cannot write the binary.
set -eu

RELEASES='https://github.com/RaunakGengiti2725/veryn./releases/download'

say() {
    printf 'veryn-install: %s\n' "$1"
}

# die STATUS MESSAGE
die() {
    printf 'veryn-install: error: %s\n' "$2" >&2
    exit "$1"
}

cleanup() {
    [ -z "${work:-}" ] || rm -rf "$work"
    [ -z "${staged:-}" ] || rm -f "$staged"
}

have() {
    command -v "$1" >/dev/null 2>&1
}

# download URL FILE: HTTPS only, TLS 1.2 or newer, HTTP errors are failures.
download() {
    if have curl; then
        curl --proto '=https' --proto-redir '=https' --tlsv1.2 \
            --fail --silent --show-error --location --output "$2" "$1"
    elif have wget; then
        # shortcut: needs GNU wget for --https-only; BusyBox wget fails here
        # with an unknown option, upgrade if BusyBox-only systems matter.
        wget --https-only --secure-protocol=TLSv1_2 --quiet --output-document="$2" "$1"
    else
        die 3 'need curl or wget to download'
    fi
}

sha256_of() {
    if have sha256sum; then
        sha256sum "$1" | cut -d ' ' -f 1
    else
        shasum -a 256 "$1" | cut -d ' ' -f 1
    fi
}

# expected_hash FILE NAME: print the hash listed for NAME. Every line must be
# "<64 lowercase hex> <space or *>name", and NAME must be listed exactly once.
expected_hash() {
    found=
    while IFS= read -r line || [ -n "$line" ]; do
        hash=${line%% *}
        rest=${line#* }
        name=${rest#[ *]}
        if [ "${#hash}" -ne 64 ] || [ "$rest" = "$name" ] || [ -z "$name" ]; then
            die 5 "malformed line in $2.sha256"
        fi
        case $hash in *[!0-9a-f]*) die 5 "malformed line in $2.sha256" ;; esac
        # A carriage return or other control character is never part of a name.
        case $name in *[[:cntrl:]]*) die 5 "malformed line in $2.sha256" ;; esac
        if [ "$name" = "$2" ]; then
            [ -z "$found" ] || die 5 "$2 is listed more than once in $2.sha256"
            found=$hash
        fi
    done <"$1"
    [ -n "$found" ] || die 5 "$2 is not listed in $2.sha256"
    printf '%s\n' "$found"
}

# check_entries ARCHIVE: the release archive holds `veryn`, licence files and
# docs/install.md. Anything else, or an unsafe path, refuses the archive.
check_entries() {
    list=$(tar -tzf "$1" 2>/dev/null) || die 5 'the archive cannot be read'
    binaries=0
    while IFS= read -r entry; do
        case $entry in
        veryn) binaries=$((binaries + 1)) ;;
        /* | *..* | *//*) die 5 "unsafe path in archive: $entry" ;;
        docs/install.md) ;;
        LICENSE*/*) die 5 "unexpected file in archive: $entry" ;;
        LICENSE*) ;;
        *) die 5 "unexpected file in archive: $entry" ;;
        esac
    done <<EOF
$list
EOF
    [ "$binaries" -eq 1 ] || die 5 'the archive must hold exactly one veryn binary'
}

target() {
    case $(uname -s) in
    Linux)
        # Releases are built for glibc only.
        if have ldd && ldd --version 2>&1 | grep -qi musl; then
            die 3 'musl Linux is not supported: no release is built for it'
        fi
        os=unknown-linux-gnu
        ;;
    Darwin) os=apple-darwin ;;
    *) die 3 "unsupported operating system: $(uname -s)" ;;
    esac
    case $(uname -m) in
    x86_64 | amd64) arch=x86_64 ;;
    arm64 | aarch64) arch=aarch64 ;;
    *) die 3 "unsupported processor: $(uname -m)" ;;
    esac
    printf '%s-%s\n' "$arch" "$os"
}

main() {
    version=${VERYN_VERSION:-}
    prefix=${VERYN_INSTALL_DIR:-}
    base=${VERYN_INSTALL_BASE_URL:-$RELEASES}
    while [ $# -gt 0 ]; do
        case $1 in
        --version | --prefix)
            [ $# -ge 2 ] || die 2 "$1 needs a value"
            if [ "$1" = --version ]; then version=$2; else prefix=$2; fi
            shift 2
            ;;
        *) die 2 "unknown argument: $1 (usage: install.sh --version TAG [--prefix DIR])" ;;
        esac
    done

    # The tag goes into a URL and a file name: accept only vN.N.N[-suffix].
    case $version in
    '') die 2 'no version given: pass --version TAG, for example --version v1.2.3' ;;
    *[!0-9A-Za-z.-]*) die 2 'the version must look like v1.2.3' ;;
    esac
    printf '%s\n' "$version" | grep -Eqx 'v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z]+(\.[0-9A-Za-z]+)*)?' ||
        die 2 'the version must look like v1.2.3'
    case $base in
    *[!0-9A-Za-z._~:/%-]*) die 2 'the base URL has characters that are not allowed' ;;
    https://?*) ;;
    *) die 2 'the base URL must start with https://' ;;
    esac
    if [ -z "$prefix" ]; then
        [ -n "${HOME:-}" ] || die 2 'HOME is not set: pass --prefix DIR'
        prefix=$HOME/.local/bin
    fi
    case $prefix in
    /*) ;;
    *) die 2 'the prefix must be an absolute path' ;;
    esac

    have sha256sum || have shasum || die 3 'need sha256sum or shasum to verify the download'
    have tar || die 3 'need tar to unpack the download'
    triple=$(target)
    archive=veryn-$version-$triple.tar.gz

    work=
    staged=
    trap cleanup EXIT
    trap 'exit 130' INT
    trap 'exit 143' HUP TERM
    work=$(mktemp -d "${TMPDIR:-/tmp}/veryn-install.XXXXXX") || die 6 'cannot create a temporary directory'

    say "downloading $archive"
    download "${base%/}/$version/$archive" "$work/archive" ||
        die 4 "cannot download $archive"
    download "${base%/}/$version/$archive.sha256" "$work/sums" ||
        die 4 "cannot download $archive.sha256"

    # Verify before anything in the archive is listed, unpacked or run.
    want=$(expected_hash "$work/sums" "$archive")
    got=$(sha256_of "$work/archive")
    if [ "$want" != "$got" ]; then
        die 5 "checksum mismatch for $archive: expected $want, got $got"
    fi
    say "checksum ok: $got"

    check_entries "$work/archive"
    mkdir "$work/unpacked"
    tar -xzf "$work/archive" -C "$work/unpacked" veryn 2>/dev/null ||
        die 5 'the archive cannot be unpacked'
    if [ ! -f "$work/unpacked/veryn" ] || [ -L "$work/unpacked/veryn" ]; then
        die 5 'veryn in the archive is not a regular file'
    fi

    # Copy next to the destination, then rename, so a failed copy never
    # leaves a half-written binary and an old binary is replaced in one step.
    mkdir -p "$prefix" 2>/dev/null || die 6 "cannot create $prefix"
    staged=$prefix/.veryn.$$.tmp
    cp "$work/unpacked/veryn" "$staged" 2>/dev/null || die 6 "cannot write to $prefix"
    chmod 755 "$staged"
    mv -f "$staged" "$prefix/veryn" || die 6 "cannot write $prefix/veryn"
    staged=

    say "installed $prefix/veryn ($version, $triple)"
    case :${PATH:-}: in
    *":$prefix:"*) ;;
    *) say "$prefix is not on PATH; add it yourself to run veryn by name" ;;
    esac
}

# Called on the last line, so a partly downloaded script runs nothing.
main "$@"

#!/bin/sh
# Install a released `veryn` binary after checking its SHA-256.
#
#   install.sh --version v1.2.3 [--prefix DIR]
#
#   --version TAG   release tag to install, required
#   --prefix DIR    directory for the binary, default $HOME/.local/bin
#
#   VERYN_INSTALL_BASE_URL  download from another https:// location that has the
#                           same layout as the release page (a mirror). The
#                           checksum is checked in exactly the same way.
#
# The script never uses sudo and never edits shell profiles. Run as root it
# behaves the same: without --prefix the binary goes under root's HOME.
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
    [ -z "${stage:-}" ] || rm -rf "$stage"
}

have() {
    command -v "$1" >/dev/null 2>&1
}

# download URL FILE: HTTPS only, TLS 1.2 or newer, HTTP errors are failures.
download() {
    curl --proto '=https' --proto-redir '=https' --tlsv1.2 \
        --fail --silent --show-error --location --output "$2" "$1"
}

sha256_of() {
    if have sha256sum; then
        sha256sum "$1" | cut -d ' ' -f 1
    else
        shasum -a 256 "$1" | cut -d ' ' -f 1
    fi
}

# is_sha256 TEXT: 64 lowercase hex digits.
is_sha256() {
    [ "${#1}" -eq 64 ] || return 1
    case $1 in *[!0-9a-f]*) return 1 ;; esac
}

# expected_hash FILE NAME: print the hash listed for NAME. Every line must be
# "<64 lowercase hex> <space or *>name", and NAME must be listed exactly once.
expected_hash() {
    found=
    while IFS= read -r line || [ -n "$line" ]; do
        hash=${line%% *}
        rest=${line#* }
        name=${rest#[ *]}
        if ! is_sha256 "$hash" || [ "$rest" = "$name" ] || [ -z "$name" ]; then
            die 5 "malformed line in $2.sha256"
        fi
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
    version=
    prefix=${HOME:+$HOME/.local/bin}
    base=${VERYN_INSTALL_BASE_URL:-$RELEASES}
    while [ $# -gt 0 ]; do
        case $1 in
        --version | --prefix)
            if [ $# -lt 2 ] || [ -z "$2" ]; then die 2 "$1 needs a value"; fi
            if [ "$1" = --version ]; then version=$2; else prefix=$2; fi
            shift 2
            ;;
        *) die 2 "unknown argument: $1 (usage: install.sh --version TAG [--prefix DIR])" ;;
        esac
    done

    # The tag goes into a URL and a file name: accept only vN.N.N[-suffix],
    # numbers without leading zeros, at most 64 characters.
    [ -n "$version" ] || die 2 'no version given: pass --version TAG, for example --version v1.2.3'
    case $version in *[!0-9A-Za-z.-]*) die 2 'the version must look like v1.2.3' ;; esac
    [ "${#version}" -le 64 ] || die 2 'the version must look like v1.2.3'
    n='(0|[1-9][0-9]*)'
    printf '%s\n' "$version" | grep -Eqx "v$n\.$n\.$n(-[0-9A-Za-z]+(\.[0-9A-Za-z]+)*)?" ||
        die 2 'the version must look like v1.2.3'
    case $base in
    *[!0-9A-Za-z._~:/%-]*) die 2 'the base URL has characters that are not allowed' ;;
    https://?*) ;;
    *) die 2 'the base URL must start with https://' ;;
    esac
    [ -n "$prefix" ] || die 2 'HOME is not set: pass --prefix DIR'
    case $prefix in
    /*) ;;
    *) die 2 'the prefix must be an absolute path' ;;
    esac

    have curl || die 3 'need curl to download'
    have sha256sum || have shasum || die 3 'need sha256sum or shasum to verify the download'
    have tar || die 3 'need tar to unpack the download'
    triple=$(target)
    archive=veryn-$version-$triple.tar.gz
    from=${base%/}/$version

    work=
    stage=
    trap cleanup EXIT
    trap 'exit 130' INT
    trap 'exit 143' HUP TERM
    work=$(mktemp -d "${TMPDIR:-/tmp}/veryn-install.XXXXXX") ||
        die 6 'cannot create a temporary directory'

    say "downloading $archive from $from"
    download "$from/$archive" "$work/archive" || die 4 "cannot download $archive"
    download "$from/$archive.sha256" "$work/sums" || die 4 "cannot download $archive.sha256"

    # Verify before anything in the archive is listed, unpacked or run.
    want=$(expected_hash "$work/sums" "$archive")
    got=$(sha256_of "$work/archive")
    is_sha256 "$got" || die 5 "cannot compute the SHA-256 of $archive"
    if [ "$want" != "$got" ]; then
        die 5 "checksum mismatch for $archive: expected $want, got $got"
    fi
    say "checksum ok: $got"

    # Only the member named `veryn` is unpacked, whatever else the archive holds.
    list=$(tar -tzf "$work/archive" 2>/dev/null) || die 5 'the archive cannot be read'
    count=$(printf '%s\n' "$list" | grep -cx veryn) || true
    [ "$count" = 1 ] || die 5 'the archive must hold exactly one veryn binary'
    mkdir "$work/unpacked"
    tar -xzf "$work/archive" -C "$work/unpacked" veryn 2>/dev/null ||
        die 5 'the archive cannot be unpacked'
    if [ ! -f "$work/unpacked/veryn" ] || [ -L "$work/unpacked/veryn" ]; then
        die 5 'veryn in the archive is not a regular file'
    fi

    # New directories are never writable by group or others.
    umask "$(printf '%03o' "$((0$(umask) | 022))")"
    mkdir -p "$prefix" 2>/dev/null || die 6 "cannot create $prefix"
    [ ! -d "$prefix/veryn" ] || die 6 "$prefix/veryn is a directory"
    # Copy into a private directory next to the destination, then rename: a
    # failed copy never leaves a half-written binary, an old binary is replaced
    # in one step, and nobody else can plant a file at the staging path.
    stage=$(mktemp -d "$prefix/.veryn.XXXXXX" 2>/dev/null) || die 6 "cannot write to $prefix"
    cp "$work/unpacked/veryn" "$stage/veryn" || die 6 "cannot write to $prefix"
    chmod 755 "$stage/veryn"
    mv -f "$stage/veryn" "$prefix/veryn" 2>/dev/null || die 6 "cannot write $prefix/veryn"

    say "installed $prefix/veryn ($version, $triple)"
    case :${PATH:-}: in
    *":$prefix:"*) ;;
    *) say "$prefix is not on PATH; add it yourself to run veryn by name" ;;
    esac
}

# One compound command on the last line: a shell runs it only once the whole
# line has arrived, so a partly downloaded script runs nothing.
{ main "$@"; exit; }

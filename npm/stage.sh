#!/usr/bin/env bash
set -euo pipefail
export LC_ALL=C

if [[ $# != 3 ]]; then
  echo 'usage: npm/stage.sh <archives-dir> <npm-dir> <version>' >&2
  exit 64
fi
archives=$1
packages=$2
version=$3

fail() {
  echo "stage: $target: $1" >&2
  exit 1
}

verify() (
  cd -- "$archives" || fail "cannot open archive directory"
  [[ -f "$archive" ]] || fail "missing archive"
  local manifest="$archive.sha256" line
  [[ -f "$manifest" ]] || fail "missing checksum"
  # Bind the checksum to this archive, including the exact filename and final newline.
  IFS= read -r line < "$manifest" &&
    [[ ${line:0:64} =~ ^[0-9a-f]{64}$ ]] &&
    printf '%s  %s\n' "${line:0:64}" "$archive" | cmp -s - "$manifest" ||
    fail "invalid checksum manifest"
  if command -v shasum >/dev/null; then
    shasum -a 256 -c "$manifest"
  else
    sha256sum -c "$manifest"
  fi
)

stage() {
  local target=$1 bin="$packages/platforms/$2/bin"
  [[ $version =~ ^[0-9A-Za-z][0-9A-Za-z._-]*$ ]] || fail "invalid version"
  local archive="veryn-$version-$target.tar.gz"
  verify || fail "checksum verification failed"
  mkdir -p "$bin"
  tar -xzf "$archives/$archive" -C "$bin" veryn || fail "cannot extract veryn"
  [[ -f "$bin/veryn" && ! -L "$bin/veryn" ]] || fail "veryn is not a regular file"
  chmod 755 "$bin/veryn"
}

stage aarch64-apple-darwin veryn-darwin-arm64
stage x86_64-apple-darwin veryn-darwin-x64
stage x86_64-unknown-linux-gnu veryn-linux-x64-gnu
stage aarch64-unknown-linux-gnu veryn-linux-arm64-gnu

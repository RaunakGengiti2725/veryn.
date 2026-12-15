# shellcheck shell=sh
# Shared by the packaging tools and tests; sourced, not run.
# install/install.sh does not use it: that script must stay one file.

# sha256_of FILE: print the SHA-256 of FILE as 64 hex digits.
sha256_of() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | cut -d ' ' -f 1
    elif command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$1" | cut -d ' ' -f 1
    else
        echo 'need sha256sum or shasum' >&2
        return 1
    fi
}

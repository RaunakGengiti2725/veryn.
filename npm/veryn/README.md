# veryn. npm launcher

This package is private and unpublished. To run veryn. from a checkout,
follow the [offline build instructions](../../docs/install.md).

The launcher runs the native binary from the matching optional package on
macOS or on Linux with glibc 2.34 or newer, on arm64 or x64. It never
downloads a binary. If the launcher reports a missing package, check that the
package it names contains an executable `bin/veryn`.

#!/usr/bin/env bash
# Pre-commit / CI gate for Grid Display.
#
#   ./scripts/dev-check.sh                 Linux checks only
#   WITH_WINDOWS=1 ./scripts/dev-check.sh  also check/build the Windows target
#
# The Windows step expects `rustup target add x86_64-pc-windows-msvc`.
# A release build with cargo-xwin is attempted only when cargo-xwin is on PATH.
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."

echo "==> cargo fmt --check"
cargo fmt --check

echo "==> cargo clippy --all-targets"
cargo clippy --all-targets

echo "==> cargo test"
cargo test

echo "==> cargo build --release"
cargo build --release

echo "==> version consistency"
./scripts/check-version.sh

if [[ "${WITH_WINDOWS:-0}" == "1" ]]; then
    if ! rustup target list --installed | grep -qx "x86_64-pc-windows-msvc"; then
        echo "error: x86_64-pc-windows-msvc is not installed" >&2
        echo "run: rustup target add x86_64-pc-windows-msvc" >&2
        exit 1
    fi

    echo "==> cargo check --target x86_64-pc-windows-msvc"
    cargo check --target x86_64-pc-windows-msvc

    if command -v cargo-xwin >/dev/null 2>&1; then
        echo "==> cargo xwin build --target x86_64-pc-windows-msvc --release"
        cargo xwin build --target x86_64-pc-windows-msvc --release
    else
        echo "==> cargo-xwin not found; skipping the Windows release build"
    fi
fi

echo "all checks passed"

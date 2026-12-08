#!/usr/bin/env bash
# Build the Linux release tarball and its SHA-256 checksum.
#
#   ./scripts/package-linux.sh
#
# Output:
#   dist/linux/grid-display-<version>-<arch>.tar.gz
#   dist/linux/grid-display-<version>-<arch>.tar.gz.sha256
#
# The tarball contains the release binary, the desktop entry, an install
# helper, the licence, the README, the changelog and the maintainer docs.
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."

./scripts/check-version.sh

version="$(sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml | head -n 1)"
arch="$(uname -m)"
name="grid-display-${version}-${arch}"

echo "==> cargo build --release"
cargo build --release

stage="$(mktemp -d "${TMPDIR:-/tmp}/grid-display-package.XXXXXX")"
trap 'rm -rf "$stage"' EXIT

root="$stage/$name"
mkdir -p "$root/docs"

install -Dm755 target/release/grid-display "$root/grid-display"
install -Dm755 packaging/linux/install.sh "$root/install.sh"
install -Dm644 packaging/linux/grid-display.desktop "$root/grid-display.desktop"
install -Dm644 LICENSE README.md CHANGELOG.md "$root/"
install -Dm644 docs/DEVELOPMENT.md docs/RELEASING.md "$root/docs/"

mkdir -p dist/linux

# GNU tar on Linux. Sorted entries and a fixed mtime keep the archive
# reproducible for an unchanged tree.
tar --sort=name \
    --mtime='UTC 2020-01-01' \
    --owner=0 --group=0 --numeric-owner \
    -C "$stage" -czf "dist/linux/${name}.tar.gz" "$name"

(
    cd dist/linux
    sha256sum "${name}.tar.gz" > "${name}.tar.gz.sha256"
)

echo
echo "packaged:"
echo "  dist/linux/${name}.tar.gz"
echo "  dist/linux/${name}.tar.gz.sha256"

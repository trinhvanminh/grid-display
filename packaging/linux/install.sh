#!/usr/bin/env bash
# Install an unpacked Grid Display Linux release for the current user.
#
#   ./install.sh
#   PREFIX=/usr/local sudo ./install.sh
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
prefix="${PREFIX:-$HOME/.local}"
bindir="$prefix/bin"
applications="$prefix/share/applications"

install -Dm755 "$here/grid-display" "$bindir/grid-display"
install -Dm644 "$here/grid-display.desktop" "$applications/grid-display.desktop"

printf 'Installed Grid Display to %s\n' "$prefix"

case ":$PATH:" in
    *":$bindir:"*) ;;
    *) printf 'Add %s to PATH to run grid-display from a shell.\n' "$bindir" ;;
esac

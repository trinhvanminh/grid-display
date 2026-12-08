#!/usr/bin/env bash
# Verify that every version reference in the repository agrees.
#
# Always checked:
#   Cargo.toml  version
#   packaging/windows/grid-display.iss  MyAppVersion
#   packaging/windows/grid-display.iss  VersionInfoVersion (4-part)
#
# When RELEASE_TAG is set (for example RELEASE_TAG=v0.2.0):
#   the tag must be v<Cargo version>
#   CHANGELOG.md must contain a "## [<Cargo version>]" section
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."

die() {
    echo "error: $*" >&2
    exit 1
}

cargo_version="$(sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml | head -n 1 | tr -d '\r')"
[[ -n "$cargo_version" ]] || die "could not read version from Cargo.toml"

iss_file="packaging/windows/grid-display.iss"
[[ -f "$iss_file" ]] || die "missing $iss_file"

iss_version="$(sed -n 's/^#define MyAppVersion "\([^"]*\)"/\1/p' "$iss_file" | head -n 1 | tr -d '\r')"
[[ -n "$iss_version" ]] || die "could not read MyAppVersion from $iss_file"

iss_file_version="$(sed -n 's/^VersionInfoVersion=//p' "$iss_file" | head -n 1 | tr -d '\r')"
[[ -n "$iss_file_version" ]] || die "could not read VersionInfoVersion from $iss_file"

expected_file_version="${cargo_version}.0"

[[ "$cargo_version" == "$iss_version" ]] ||
    die "Cargo.toml version ($cargo_version) != Inno MyAppVersion ($iss_version)"

[[ "$iss_file_version" == "$expected_file_version" ]] ||
    die "Inno VersionInfoVersion ($iss_file_version) != $expected_file_version"

if [[ -n "${RELEASE_TAG:-}" ]]; then
    [[ "$RELEASE_TAG" == "v$cargo_version" ]] ||
        die "release tag $RELEASE_TAG does not match v$cargo_version"

    grep -q "^## \[$cargo_version\]" CHANGELOG.md ||
        die "CHANGELOG.md has no '## [$cargo_version]' section"
fi

echo "version references are consistent: $cargo_version"

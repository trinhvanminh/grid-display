#!/usr/bin/env bash
# Verify that every version reference in the repository agrees.
#
# Always checked:
#   Cargo.toml  version (the single source of truth)
#   packaging/windows/grid-display.iss  derives its versions from MyAppVersion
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

iss_contents="$(tr -d '\r' < "$iss_file")"

grep -Fqx 'AppVersion={#MyAppVersion}' <<< "$iss_contents" ||
    die "$iss_file must use MyAppVersion for AppVersion"

grep -Fqx 'OutputBaseFilename=GridDisplay-{#MyAppVersion}-x64-setup' <<< "$iss_contents" ||
    die "$iss_file must use MyAppVersion for the installer filename"

grep -Fqx 'VersionInfoVersion={#MyAppVersion}.0' <<< "$iss_contents" ||
    die "$iss_file must derive VersionInfoVersion from MyAppVersion"

if [[ -n "${RELEASE_TAG:-}" ]]; then
    [[ "$RELEASE_TAG" == "v$cargo_version" ]] ||
        die "release tag $RELEASE_TAG does not match v$cargo_version"

    grep -q "^## \[$cargo_version\]" CHANGELOG.md ||
        die "CHANGELOG.md has no '## [$cargo_version]' section"
fi

echo "version references are consistent: $cargo_version"

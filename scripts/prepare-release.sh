#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."

die() {
    echo "error: $*" >&2
    exit 1
}

write_output() {
    if [[ -n "${GITHUB_OUTPUT:-}" ]]; then
        printf '%s=%s\n' "$1" "$2" >> "$GITHUB_OUTPUT"
    fi
}

command -v git-cliff >/dev/null 2>&1 ||
    die "git-cliff is required; install it with: cargo install git-cliff --locked"

cargo_version="$(sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml | head -n 1)"
[[ -n "$cargo_version" ]] || die "could not read version from Cargo.toml"

previous_tag="$(git describe --tags --match 'v[0-9]*' --abbrev=0 2>/dev/null)" ||
    die "no previous release tag found"
[[ "${previous_tag#v}" == "$cargo_version" ]] ||
    die "Cargo.toml version ($cargo_version) does not match latest release tag ($previous_tag)"

bumped_tag="$(git-cliff --config cliff.toml --bumped-version)"
if [[ "$bumped_tag" == "$previous_tag" ]]; then
    echo "no release-worthy commits since $previous_tag; no release PR needed"
    write_output release false
    exit 0
fi

[[ "$bumped_tag" =~ ^v([0-9]+\.[0-9]+\.[0-9]+)$ ]] ||
    die "git-cliff returned unsupported version: $bumped_tag"
next_version="${BASH_REMATCH[1]}"

if grep -Fq "## [$next_version]" CHANGELOG.md; then
    die "CHANGELOG.md already has a section for $next_version"
fi

sed -i -E "s/^version = \"[^\"]+\"$/version = \"$next_version\"/" Cargo.toml
updated_version="$(sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml | head -n 1)"
[[ "$updated_version" == "$next_version" ]] ||
    die "could not update Cargo.toml to version $next_version"

cargo check
./scripts/update-changelog.sh
RELEASE_TAG="$bumped_tag" ./scripts/check-version.sh

write_output release true
write_output version "$next_version"
echo "prepared release $bumped_tag"

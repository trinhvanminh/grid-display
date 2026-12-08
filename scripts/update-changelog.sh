#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."

die() {
    echo "error: $*" >&2
    exit 1
}

command -v git-cliff >/dev/null 2>&1 ||
    die "git-cliff is required; install it with: cargo install git-cliff --locked"

cargo_version="$(sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml | head -n 1)"
[[ -n "$cargo_version" ]] || die "could not read version from Cargo.toml"

grep -Fqx '## [Unreleased]' CHANGELOG.md ||
    die "CHANGELOG.md has no '## [Unreleased]' section"

if ! awk '
    $0 == "## [Unreleased]" {
        in_unreleased = 1
        next
    }
    in_unreleased && /^## \[/ {
        exit
    }
    in_unreleased && /[^[:space:]]/ {
        found_entries = 1
    }
    END {
        exit found_entries ? 1 : 0
    }
' CHANGELOG.md; then
    die "the Unreleased section has manual entries; move them into commits before generating"
fi

if grep -Fq "## [$cargo_version]" CHANGELOG.md; then
    die "CHANGELOG.md already has a section for $cargo_version"
fi

previous_tag="$(git describe --tags --match 'v[0-9]*' --abbrev=0 2>/dev/null)" ||
    die "no previous release tag found; keep the initial release changelog curated"

commit_count="$(git rev-list --count "$previous_tag"..HEAD)"
(( commit_count > 0 )) || die "no commits since $previous_tag to add to the changelog"

generated_dir="$(mktemp -d)"
generated="$generated_dir/CHANGELOG.md"
updated="$(mktemp .CHANGELOG.md.XXXXXX)"
trap 'rm -f "$generated" "$updated"; rmdir "$generated_dir"' EXIT

git-cliff --config cliff.toml --unreleased --tag "v$cargo_version" --output "$generated"
grep -Fq "## [$cargo_version]" "$generated" ||
    die "git-cliff did not generate a section for $cargo_version"

awk -v generated="$generated" '
    $0 == "## [Unreleased]" {
        print
        print ""
        while ((getline line < generated) > 0) {
            print line
        }
        close(generated)
        print ""
        replacing_unreleased = 1
        found_unreleased = 1
        next
    }
    replacing_unreleased && /^## \[/ {
        replacing_unreleased = 0
    }
    replacing_unreleased {
        next
    }
    {
        print
    }
    END {
        if (!found_unreleased) {
            exit 1
        }
    }
' CHANGELOG.md > "$updated"

mv "$updated" CHANGELOG.md
if [[ -n "${GITHUB_OUTPUT:-}" ]]; then
    printf 'version=%s\n' "$cargo_version" >> "$GITHUB_OUTPUT"
fi
echo "updated CHANGELOG.md for $cargo_version"

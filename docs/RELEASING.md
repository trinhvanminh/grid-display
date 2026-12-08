# Release process

This document describes how Grid Display is versioned, built, packaged and
published. It is written so a new maintainer can cut a release without prior
context.

Development workflow and architecture live in
[`DEVELOPMENT.md`](DEVELOPMENT.md).

---

## 1. Versioning policy

- The project follows [Semantic Versioning](https://semver.org/).
- While the major version is `0`, minor bumps may contain user-visible changes
  and patch bumps contain fixes. Breaking state or CLI changes still require a
  minor bump and a migration note.
- The Git tag is `v<version>` (for example `v0.2.0`).
- A release is cut from a commit where every check passes. Do not tag a dirty
  tree.

### Version references

The version appears in several places. `scripts/check-version.sh` is the source
of truth and fails if they disagree.

| File | Field | Example |
| --- | --- | --- |
| `Cargo.toml` | `version` | `0.1.0` |
| `Cargo.lock` | root package `grid-display` version | updated by Cargo |
| `packaging/windows/grid-display.iss` | `#define MyAppVersion` | `0.1.0` |
| `packaging/windows/grid-display.iss` | `VersionInfoVersion` | `0.1.0.0` |
| `CHANGELOG.md` | `## [<version>] - YYYY-MM-DD` | `## [0.1.0] - 2026-12-09` |
| Git tag | `v<version>` | `v0.1.0` |

`VersionInfoVersion` is a four-part Windows file version: append `.0` to the
three-part SemVer when there is no pre-release suffix.

Do **not** change the Inno Setup `AppId` or the state/WebView directory names
between releases. They are the upgrade and data compatibility contract.

---

## 2. Release checklist

Copy this into the release pull request or issue.

- [ ] All intended changes are merged; no release-blocking bugs remain.
- [ ] `CHANGELOG.md` is updated (new `## [version] - date`, fresh `Unreleased`).
- [ ] Version bumped in `Cargo.toml` and the Inno Setup script.
- [ ] `Cargo.lock` refreshed and committed.
- [ ] `./scripts/check-version.sh` passes.
- [ ] `./scripts/dev-check.sh` passes.
- [ ] `WITH_WINDOWS=1 ./scripts/dev-check.sh` passes (or the release workflow
      does the equivalent).
- [ ] Linux smoke test passes on X11/XWayland and native Wayland.
- [ ] Windows runtime matrix in `docs/DEVELOPMENT.md` passes on a real machine.
- [ ] Linux tarball built, checksummed and install-tested from the tarball.
- [ ] Windows installer built, checked on a clean VM, and checksummed.
- [ ] Installer and executables are signed if a certificate is available.
- [ ] Tag `v<version>` pushed.
- [ ] GitHub release published with notes and all artifacts.
- [ ] Downloaded artifacts verified on a clean machine/container.
- [ ] Announcement/changelog link shared.

---

## 3. Bump the version

Edit the files directly; do not script a blind search-and-replace across the
repository.

1. `Cargo.toml`:

   ```toml
   version = "0.2.0"
   ```

2. `packaging/windows/grid-display.iss`:

   ```ini
   #define MyAppVersion "0.2.0"
   ...
   VersionInfoVersion=0.2.0.0
   ```

3. `CHANGELOG.md`: move items from `## [Unreleased]` into a dated
   `## [0.2.0] - YYYY-MM-DD` section and leave a new empty `## [Unreleased]`.

4. Refresh the lock file and check everything:

   ```bash
   cargo check
   ./scripts/check-version.sh
   ```

5. Commit:

   ```bash
   git add Cargo.toml Cargo.lock packaging/windows/grid-display.iss CHANGELOG.md
   git commit -m "Release 0.2.0"
   ```

---

## 4. Preflight checks

```bash
./scripts/dev-check.sh
WITH_WINDOWS=1 ./scripts/dev-check.sh
```

The second command requires the MSVC target and, for the release build,
`cargo-xwin`. It runs:

```text
cargo fmt --check
cargo clippy --all-targets
cargo test
cargo build --release
scripts/check-version.sh
cargo check --target x86_64-pc-windows-msvc
cargo xwin build --target x86_64-pc-windows-msvc --release
```

Also run the Linux manual matrix in `docs/DEVELOPMENT.md` from a clean profile.
The Windows runtime matrix must be completed on Windows; the original
development environment could only compile the Windows backend.

---

## 5. Linux release artifact

Build the tarball and checksum:

```bash
./scripts/package-linux.sh
```

Output:

```text
dist/linux/grid-display-<version>-<arch>.tar.gz
dist/linux/grid-display-<version>-<arch>.tar.gz.sha256
```

The archive contains:

```text
grid-display-<version>-<arch>/
  grid-display
  install.sh
  grid-display.desktop
  LICENSE
  README.md
  CHANGELOG.md
  docs/DEVELOPMENT.md
  docs/RELEASING.md
```

Verify it the way a user will:

```bash
cd dist/linux
sha256sum -c ./*.sha256
cd ../..

tmp="$(mktemp -d)"
tar -xzf dist/linux/grid-display-0.1.0-x86_64.tar.gz -C "$tmp"
PREFIX="$tmp/prefix" "$tmp/grid-display-0.1.0-x86_64/install.sh"

XDG_CONFIG_HOME="$tmp/config" \
XDG_DATA_HOME="$tmp/data" \
GDK_BACKEND=x11 \
"$tmp/prefix/bin/grid-display"
```

The archive does **not** bundle GTK3, WebKitGTK or X11 libraries. The target
machine must provide them. Document the distribution packages in the release
notes when needed.

Optionally validate the desktop entry:

```bash
desktop-file-validate packaging/linux/grid-display.desktop
```

---

## 6. Windows release artifact

### Build the executable

Native Windows (preferred):

```powershell
cargo build --target x86_64-pc-windows-msvc --release
```

Cross-compilation from Linux (supported):

```bash
cargo xwin build --target x86_64-pc-windows-msvc --release
```

Executable:

```text
target\x86_64-pc-windows-msvc\release\grid-display.exe
```

The MSVC build links `WebView2Loader` statically. It dynamically links the C
runtime, so the target needs the **VC++ 2015–2022 Redistributable (x64)** and
the **WebView2 Evergreen Runtime**. The installer checks both.

### Build the installer

Inno Setup cannot natively cross-compile; run this on Windows (a Windows VM is
the supported path):

```powershell
iscc packaging\windows\grid-display.iss
```

Output:

```text
dist\windows\GridDisplay-<version>-x64-setup.exe
```

Installer behaviour:

- Per-machine install to `Program Files\Grid Display` (admin required).
- Optional desktop shortcut.
- Checks for WebView2 and the VC++ runtime before installing and explains where
  to get them.
- Does not remove `%APPDATA%\GridDisplay` or `%LOCALAPPDATA%\GridDisplay` on
  uninstall, so user state survives a reinstall.

### Optional code signing

If you have an Authenticode certificate, sign the executable **before** building
the installer, then sign the installer:

```powershell
signtool sign /fd SHA256 /tr http://timestamp.digicert.com /td SHA256 `
  /sha1 <CERT_THUMBPRINT> `
  target\x86_64-pc-windows-msvc\release\grid-display.exe

iscc packaging\windows\grid-display.iss

signtool sign /fd SHA256 /tr http://timestamp.digicert.com /td SHA256 `
  /sha1 <CERT_THUMBPRINT> `
  dist\windows\GridDisplay-<version>-x64-setup.exe
```

No certificate is configured in this repository. Unsigned releases will show
SmartScreen warnings.

### Check the binary imports

From Linux, confirm the static WebView2 loader and the dynamic CRT:

```bash
llvm-readobj --coff-imports \
  target/x86_64-pc-windows-msvc/release/grid-display.exe \
  | grep -iE "WebView2Loader|VCRUNTIME|ucrtbase"
```

Expected: `VCRUNTIME140.dll`, `VCRUNTIME140_1.dll` and API-set CRT DLLs; no
`WebView2Loader.dll`.

### Clean-VM verification

- [ ] Fresh Windows 10/11 VM without Rust or Visual Studio.
- [ ] WebView2 Runtime and VC++ x64 runtime installed.
- [ ] Installer completes and creates the Start Menu entry.
- [ ] App launches, covers the work area, and creates a web cell.
- [ ] Program embedding and window picking work.
- [ ] State and cookies survive a restart.
- [ ] Uninstall removes the program and leaves the state directories.
- [ ] Installer refuses to run (with a useful message) when a prerequisite is
      missing.

Generate a checksum:

```powershell
Get-FileHash dist\windows\GridDisplay-0.1.0-x64-setup.exe -Algorithm SHA256
```

---

## 7. Tag and publish

```bash
git status
git tag -a v0.2.0 -m "Grid Display 0.2.0"
git push origin main
git push origin v0.2.0
```

Create the GitHub release:

- Title: `Grid Display 0.2.0`.
- Notes: copy the `CHANGELOG.md` section.
- Attach:
  - `grid-display-<version>-<arch>.tar.gz`
  - `grid-display-<version>-<arch>.tar.gz.sha256`
  - `GridDisplay-<version>-x64-setup.exe`
  - `GridDisplay-<version>-x64-setup.exe.sha256`
  - optionally the standalone `grid-display.exe` and its checksum.
- Mark pre-releases as pre-release; do not mark a broken build as latest.

### Automated release workflow

`.github/workflows/release.yml` mirrors the manual steps:

1. Triggered by pushing a tag matching `v*`.
2. Linux job runs `scripts/package-linux.sh` with `RELEASE_TAG` set, which
   verifies the tag, versions and changelog.
3. Windows job builds the exe natively, installs Inno Setup with Chocolatey,
   compiles the installer and writes SHA-256 files.
4. Publish job downloads both artifact sets and creates a GitHub release.

Review the workflow before enabling it. It has not been executed in the original
development environment, and it publishes automatically on a tag push. If you
want a manual gate, change the trigger to `workflow_dispatch` or add an
environment approval. Signing is not part of the workflow; add your certificate
through repository secrets and a signing step if required.

`.github/workflows/ci.yml` runs format, clippy, tests and the Linux release
build, plus Windows check/build on every push and pull request.

---

## 8. Rollback and incident handling

- **Broken installer but working binary:** mark the release as a pre-release,
  remove the installer asset or replace it, and publish a patch release.
- **Broken binary:** publish a patch release promptly. Do not silently move or
  delete the tag; users may have cached it.
- **Broken state migration:** publish a fix with a migration. Users can recover
  a corrupt file from `state.json.corrupt` or delete the state file to start
  fresh; document this in the issue.
- **Security issue:** publish a patch, describe the affected versions, and
  rotate any credentials that were exposed. Never commit certificates or
  signing secrets.
- **Bad release notes:** edit the release; no new tag is needed.

---

## 9. Maintenance handover checklist

- [ ] Repository access and branch protection configured.
- [ ] GitHub Actions enabled; workflow permissions reviewed (`contents: write`
      is required by the release job).
- [ ] CI has been run at least once on the repository.
- [ ] Windows test VM available and snapshotted.
- [ ] Code-signing decision made; certificate and timestamping procedure
      documented in your secret store, not in the repository.
- [ ] Inno Setup version recorded (6.3+).
- [ ] Release cadence and announcement channel agreed.
- [ ] `AppId`, state paths, WebView paths and JSON field names treated as stable
      contracts.
- [ ] Known limitations from `README.md` and `docs/DEVELOPMENT.md` carried into
      release notes where relevant.
- [ ] Backup/ownership of the GitHub organisation, package registry and any
      signing identity transferred.

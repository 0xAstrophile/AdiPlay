# GitHub Setup — 0xAstrophile/AdiPlay

Everything on GitHub is in English: the repository description, topics,
release notes, and this guide.

Repository: <https://github.com/0xAstrophile/AdiPlay>
SSH remote: `git@github.com:0xAstrophile/AdiPlay.git`

## 1. Repository description and topics

On the repository page, click the gear icon next to **About** and fill in:

**Description** (recommended):

> AdiPlay-Native — a lightweight native Windows music player built in Rust
> (egui/eframe). No WebView2, no ads, no login: one standalone EXE, an NSIS
> installer, and a portable build.

Shorter alternative:

> Native Windows music player in Rust (egui) — single EXE, no WebView2,
> installer + portable builds.

**Website:** leave empty, or use
`https://github.com/0xAstrophile/AdiPlay/releases/latest`.

**Topics** (paste them one by one, or as a comma-separated list where the
UI allows it):

```text
rust, egui, eframe, windows, desktop-app, music-player, audio-player,
native, portable, nsis, rodio, lyrics, streaming, no-webview
```

Suggested About checkboxes: keep **Releases** visible; **Packages** and
**Deployments** can be turned off.

## 2. Create the repository

1. On GitHub, choose **New repository**.
2. Owner: `0xAstrophile`, name: `AdiPlay`.
3. Do **not** initialize it with a README, `.gitignore`, or license —
   an empty repository makes the first push a clean fast-forward.
4. If the repository already exists with an initial commit, either delete
   that initial commit or pull it first (`git pull --rebase origin main`)
   before pushing.

## 3. Before the first push: keep build output out of Git

The local folder contains build output and release binaries that must not
be committed (`target/`, source ZIPs, the setup EXE, screenshots). Create
a `.gitignore` in the project root first:

```gitignore
/target/
/dist/
*.zip
AdiPlay-Native-Setup.exe
release-notes.md
```

Then check `git status` before committing and make sure only source,
assets, `Cargo.toml`, `Cargo.lock`, `installer.nsi`, `.github/`, and
`docs/` are staged.

## 4. Push over SSH

Make sure your SSH key is added to GitHub (**Settings → SSH and GPG keys**),
then verify the connection:

```bash
ssh -T git@github.com
# Hi 0xAstrophile! You've successfully authenticated, but GitHub does not
# provide shell access.
```

First push from the project folder:

```bash
cd adiplay-native
git init -b main
git add .
git status            # review what is staged before committing
git commit -m "AdiPlay-Native: initial import"
git remote add origin git@github.com:0xAstrophile/AdiPlay.git
git push -u origin main
```

Later pushes are just:

```bash
git add .
git commit -m "Describe the change"
git push
```

Pushing to `main` triggers the **CI** workflow
([`.github/workflows/ci.yml`](../.github/workflows/ci.yml)): `cargo check`
and `cargo test` on Ubuntu and Windows.

One repository setting to confirm once: **Settings → Actions → General →
Workflow permissions** should allow read and write permissions, so the
release workflow can publish GitHub Releases. The workflow already
requests `contents: write`; this setting is the repository-level ceiling.

## 5. Publish a release (tag push)

Releases are fully automated by
[`.github/workflows/release.yml`](../.github/workflows/release.yml).
Pushing a `v*` tag builds the real Windows MSVC executable on a
`windows-latest` runner (Rust stable, static CRT), builds the NSIS
installer, zips the portable build, computes SHA-256 and MD5 checksums,
and publishes a GitHub Release with all assets attached.

### Version checklist (before tagging)

The workflow refuses to release when the tag and the app disagree, so
update all three places to the same version, for example `3.1.3`:

1. `Cargo.toml` — `version = "3.1.3"` under `[package]`.
2. `src/main.rs` — `const VERSION: &str = "v3.1.3-native";`
3. `installer.nsi` — `DisplayVersion` (the workflow also rewrites this
   from the tag during the build, but keep the file in sync anyway).

### Release notes

Notes are taken from, in order:

1. The matching section of `CHANGELOG.md`, if the file exists — a
   `## [3.1.3]` (or `## v3.1.3`) heading, up to the next `##` heading.
2. The annotated tag message (`git tag -a ... -m "..."`).
3. A one-line fallback, if neither exists.

A downloads list and the SHA-256/MD5 checksum tables are appended
automatically. Write notes in English, for example:

```markdown
## [3.1.3] - 2026-12-25

### Added
- ...

### Fixed
- ...
```

### Tag and push

```bash
git add .
git commit -m "Release v3.1.3"
git push origin main

git tag -a v3.1.3 -m "AdiPlay-Native v3.1.3

- Short English summary of what changed.
- One bullet per highlight."
git push origin v3.1.3
```

Tag format notes:

- Use `vX.Y.Z` (for example `v3.1.3`). `vX.Y.Z-native` is also accepted
  and normalized to `X.Y.Z` for the version check.
- Tags containing `-alpha`, `-beta`, `-rc`, or `-pre` are published as
  pre-releases.
- Never move a tag that has already produced a release; publish a new
  patch version instead. If a run fails before publishing, fix the cause,
  delete the tag locally and on GitHub
  (`git tag -d v3.1.3 && git push origin :refs/tags/v3.1.3`), then retag.

### Release assets

Each release publishes:

| Asset | What it is |
| --- | --- |
| `AdiPlay-Native-Setup.exe` | NSIS installer, per-user, no admin rights needed |
| `AdiPlay-Native.msi` | WiX MSI installer, per-user (pick one installer) |
| `AdiPlay-Native.msix` | MSIX package, unsigned/Store-ready unless a signing certificate is configured |
| `AdiPlay-Native-Portable-vX.Y.Z.zip` | Portable build (single EXE inside) |
| `AdiPlay-Native.exe` | Standalone executable |
| `*.sha256` | SHA-256 checksum file per asset |
| `*.md5` | MD5 checksum file per asset |

Users can verify a download in PowerShell:

```powershell
Get-FileHash .\AdiPlay-Native-Setup.exe -Algorithm SHA256
```

and compare it with the matching `.sha256` file (format:
`<hash>  <filename>`, the same format `sha256sum`/`md5sum` use).

### Dry run (build without publishing)

Actions → **Release** → **Run workflow** builds and verifies every
package (EXE, NSIS, MSI, MSIX, portable ZIP, checksums) and keeps them
as workflow artifacts for 30 days, but publishes nothing. Use it to
test the pipeline without moving tags — for example as the first run
after an Actions billing lock is lifted.

### If Actions is billing-locked

Jobs that fail in seconds with a billing annotation are an account
billing lock, not a workflow problem. Standard runners are free for
this public repository, so do not pay or add a card before checking
**Settings → Billing & Licensing** and, if the charge is not
recognisable, asking GitHub Support to review the lock. Step-by-step
guide with a ready-to-send support message:
[docs/PACKAGING.md](PACKAGING.md#if-actions-is-billing-locked-fix-it-without-paying).

## 6. Troubleshooting

- **"Tag … does not match Cargo.toml version …"** — the version checklist
  in section 5 was skipped. Bump the version everywhere, commit, delete
  and recreate the tag.
- **Release step fails with a permission error** — check the Workflow
  permissions setting in section 4.
- **CI fails on Linux with a missing system library** — add the missing
  `-dev` package to the `apt-get install` list in `ci.yml`.
- **A release asset is missing** — the publish step uses
  `fail_on_unmatched_files: true`, so the run fails loudly instead of
  publishing an incomplete release; the same files are also kept as a
  workflow artifact for 30 days.

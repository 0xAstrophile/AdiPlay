# Packaging — MSI, MSIX, Microsoft Store, and GitHub Releases

AdiPlay-Native ships in four Windows forms, all built from the same
single `AdiPlay-Native.exe` (Rust/egui, static CRT, no WebView2):

| Package | File | Install scope | Signed? | Best for |
| --- | --- | --- | --- | --- |
| NSIS installer | `AdiPlay-Native-Setup.exe` | Per-user, no admin | No (SmartScreen warning) | Most users downloading from GitHub |
| MSI installer | `AdiPlay-Native.msi` | Per-user, no admin | No (SmartScreen warning) | Users/IT who prefer MSI, silent installs |
| MSIX package | `AdiPlay-Native.msix` | Per-user, sandboxed container | Unsigned = Store-ready; sign to sideload | Microsoft Store submission |
| Portable ZIP | `AdiPlay-Native-Portable-vX.Y.Z.zip` | None (unzip and run) | No | Trying it out, USB sticks |

Pick **one** installer per machine. The NSIS, MSI, and MSIX installs do
not know about each other, and stacking them leaves duplicate shortcuts
and uninstall entries. Your library (`store.json` + downloads) lives in
`%LOCALAPPDATA%\AdiPlay-Native` for the NSIS/MSI/portable forms and
survives upgrades and uninstalls; the MSIX form keeps its data inside
the package container instead (see "MSIX data location" below).

Everything in `packaging/` is version-driven from `Cargo.toml`: bump the
version there (plus `VERSION` in `src/main.rs`), and the MSI version,
the MSIX `X.Y.Z.0` version, and the release tag check all follow.

## MSI installer (WiX)

Source: [`packaging/wix/AdiPlay.wxs`](../packaging/wix/AdiPlay.wxs)
(WiX v4/v5 schema), license text in `packaging/wix/License.rtf`.

- Per-user install to `%LOCALAPPDATA%\AdiPlay` — no administrator
  rights, matching the NSIS installer's behaviour. The library folder
  `%LOCALAPPDATA%\AdiPlay-Native` is separate and never touched.
- Desktop + Start Menu shortcuts, Add/Remove Programs entry with the
  app icon (`assets/icon.ico`), publisher, and project links.
- `MajorUpgrade`: a newer MSI replaces an older one in place; installing
  an older MSI over a newer one is blocked with an explanation.
- The `UpgradeCode` in the `.wxs` is the product's permanent identity.
  **Never change it**, or upgrades and uninstalls break.
- Silent install/uninstall (per-user context):
  `msiexec /i AdiPlay-Native.msi /quiet` and
  `msiexec /x AdiPlay-Native.msi /quiet`.

Build it on Windows (needs the .NET SDK):

```powershell
dotnet tool install --global wix --version 5.0.2
wix extension add -g WixToolset.UI.wixext/5.0.2
pwsh packaging\build-msi.ps1
```

WiX is pinned to 5.0.2 on purpose: WiX v6+ moved to the Open Source
Maintenance Fee (OSMF) EULA, while v5 is plain MIT and builds this
`.wxs` unchanged. Note that WiX itself only supports running on
Windows — on Linux/macOS `wix build` refuses valid directory names and
then fails to load `msi.dll` — so the release MSI is built by the
workflow's Windows runner (or any Windows PC).

On Linux the same MSI can still be built and verified with
[wixl](https://gitlab.gnome.org/GNOME/msitools) (msitools) from the
WiX v3-schema twin source
[`packaging/wix/AdiPlay.v3.wxs`](../packaging/wix/AdiPlay.v3.wxs):

```bash
sudo apt install wixl   # Debian/Ubuntu
python packaging/build-msi.py
```

Both sources carry the same `UpgradeCode` and component GUIDs (CI
checks they stay in sync), so the two MSIs upgrade each other in
place. The only difference: wixl has no UI support, so its MSI
installs with the basic Windows Installer progress UI instead of the
license wizard.

## MSIX package (Microsoft Store / sideload)

Source: [`packaging/msix/AppxManifest.xml`](../packaging/msix/AppxManifest.xml)
plus tile/logo PNGs in `packaging/msix/Assets/` (regenerate with
`python packaging/msix/generate-assets.py` after a logo change).
The app is packaged as a full-trust desktop-bridge Win32 app
(`Windows.FullTrustApplication`, `runFullTrust` + `internetClient`
capabilities), x64, Windows 10 version 1809 or later.

Build it:

```powershell
# Windows, with the Windows 10/11 SDK (makeappx). Unsigned by default.
pwsh packaging\build-msix.ps1
```

```bash
# Any OS, no SDK: assembles the same unsigned package (OPC container,
# AppxBlockMap.xml with SHA-256 block hashes) in pure Python.
python packaging/build-msix.py
```

### Identity placeholders — read this before submitting

`Identity Name="AdiPlay"`, `Publisher="CN=AdiPlay"`, and
`PublisherDisplayName="AdiPlay"` in the manifest are **placeholders**.
A Store submission must carry the three values Partner Center assigns
when the app name is reserved (Product management → Product identity),
copied character for character. Pass them to the build script instead
of editing the manifest:

```powershell
pwsh packaging\build-msix.ps1 `
    -IdentityName "<Partner Center Identity Name>" `
    -Publisher "CN=<Partner Center Publisher GUID>" `
    -PublisherDisplayName "<Partner Center Publisher Display Name>"
```

The release workflow does the same automatically when the repository
variables `MSIX_IDENTITY_NAME`, `MSIX_PUBLISHER`, and
`MSIX_PUBLISHER_DISPLAY_NAME` are set (Settings → Secrets and variables
→ Actions → Variables).

### Signing: Store vs sideload

- **Microsoft Store:** upload the package **unsigned**. Microsoft
  re-signs it with its own certificate after certification. No
  code-signing certificate needs to be bought for the MSIX route.
- **Sideloading** (installing the `.msix` directly, outside the Store):
  Windows refuses unsigned packages. Sign with a certificate whose
  subject **exactly matches** the manifest `Publisher`, and trust that
  certificate on the target machine first (Local Machine → Trusted
  People, needs admin). `build-msix.ps1 -CertificatePath cert.pfx
  -CertificatePassword ...` does the signing; the release workflow
  signs automatically when the `MSIX_CERTIFICATE_BASE64` (base64 of the
  `.pfx`) and `MSIX_CERTIFICATE_PASSWORD` secrets are configured.
  A self-signed certificate is fine for your own machines; it does not
  remove SmartScreen-style trust prompts for other people.
- The MSIX version is `X.Y.Z.0`. The fourth part is reserved by the
  Store and must stay `0`.

### MSIX data location

Inside MSIX, `%LOCALAPPDATA%` is redirected into the package container
(`%LOCALAPPDATA%\Packages\<Identity>\LocalCache\Local\AdiPlay-Native`).
Consequences: the MSIX install does **not** share its library with an
NSIS/MSI/portable install, and uninstalling the MSIX deletes its
container data. Export or copy `store.json` first if it matters.

## Verify the packages

```bash
python packaging/verify-packages.py            # both, from dist/
python packaging/verify-packages.py dist/AdiPlay-Native.msix
```

Structural checks on any OS: container format, manifest identity and
version against `Cargo.toml`, full-trust entry point, capabilities,
every referenced logo at its exact pixel size (plus the scale/target
variants), block-map hashes recomputed, MSI product name/version/icon
source, pinned `UpgradeCode`. The release workflow runs this before
publishing. It cannot prove Windows will install the packages — do one
real install/uninstall/upgrade test on Windows for each form before
announcing a release, and submit the MSIX to Partner Center's
pre-certification (WACK) when preparing a Store submission.

## GitHub release workflow

[`.github/workflows/release.yml`](../.github/workflows/release.yml)
builds everything on a `windows-latest` runner and publishes the
GitHub Release (EXE, NSIS setup, MSI, MSIX, portable ZIP, SHA-256/MD5
checksums, notes from `CHANGELOG.md`). Pushing a `vX.Y.Z` tag is the
only step; the workflow refuses to run if the tag, `Cargo.toml`, and
`src/main.rs` `VERSION` disagree. Full checklist:
[docs/GITHUB-SETUP.md](GITHUB-SETUP.md).

The workflow also has a **manual dry-run mode** (Actions → Release →
Run workflow, optional tag input): it builds and verifies every
package and keeps them as workflow artifacts for 30 days, but
publishes nothing. Use it to test the pipeline without touching tags —
in particular, as the first run after an Actions billing lock (below)
is lifted.

### If Actions is billing-locked: fix it without paying

Symptom: jobs fail in seconds, never start, with an annotation like
*"The job was not started because recent account payments have failed
or your spending limit needs to be increased"* or *"…your account is
locked due to a billing issue"*. Nothing is wrong with the workflows;
the lock is on the account that owns the repository
(`0xAstrophile`). Key facts first:

- **Standard GitHub-hosted runners (`ubuntu-latest`, `windows-latest`)
  are free and unlimited for public repositories.** These workflows
  use only standard runners, so a public `0xAstrophile/AdiPlay` should
  cost $0 forever. (Larger runners are billed even on public repos —
  never switch to one.)
- A lock therefore comes from the account's billing state, not from
  this repo's usage: a declined payment, a failed authorization hold
  (for example from a Copilot trial signup or raising a budget — this
  can lock a free account even with no balance and no payment method
  left on file), or a budget with *"Stop usage when budget limit is
  reached"* that is already spent (a $0 Actions budget counts as spent
  immediately).

Do this, in order — **do not add a card or pay anything until you know
exactly what the charge is**:

1. Open **Settings → Billing & Licensing** (older UI: *Billing &
   plans*) for the `0xAstrophile` account. Check **Payment
   information** (failed/expired card?), **Usage** (what was actually
   consumed, by which repo?), and **Budgets and alerts** (any budget
   at 100% with stop-usage enabled?).
2. If a stop-usage budget is the blocker, delete that budget or clear
   *"Stop usage when budget limit is reached"*. Staying safe from
   charges does not need it: a public repo + standard runners + no
   payment method on file cannot generate a bill.
3. Confirm the repository is **public** (Settings → General →
   Danger Zone shows the current visibility). Private repos draw from
   a monthly included-usage quota and stop when it runs out; public
   repos do not.
4. If there is a charge you do not recognise, or no charge at all but
   the account is still locked, **contact GitHub Support** instead of
   paying: <https://support.github.com> → Billing. Removing the
   payment method alone does not lift a lock; Support has to review
   it. Ready-to-send text:

   > Subject: Billing lock blocking GitHub Actions on a public repository
   >
   > Hello, my account `0xAstrophile` appears to be billing-locked and
   > GitHub Actions jobs in my public repository `0xAstrophile/AdiPlay`
   > fail to start with a billing annotation. The repository is public
   > and only uses standard GitHub-hosted runners, which are free, and
   > I do not intend to use any paid services. I do not recognise any
   > outstanding charge. Could you please review the lock, waive/remove
   > any incorrect charge, and unlock Actions for my account? Thank you.

5. If there *is* a legitimate small charge (for example a paid product
   you actually used), paying it unlocks the account automatically,
   which GitHub says can take up to 24 hours. That is the only case
   where paying is the fix.
6. After the lock lifts, run **Actions → Release → Run workflow**
   (dry run) first and check the artifacts, then push the release tag
   as usual. Re-running the old failed runs also works once unlocked.

While Actions is locked, releases are still possible by hand: build
the packages locally (`cargo build --release --target
x86_64-pc-windows-msvc`, NSIS, `packaging\build-msi.ps1`,
`packaging\build-msix.ps1`), then attach the files to a release in the
GitHub web UI or with `gh release create vX.Y.Z dist/*`. GitHub
Releases themselves do not need Actions.

## Microsoft Store submission

The MSIX in this repo is submission-ready in structure, but a Store
listing is an account + review process, not just a file upload. What
it takes, and where the hard limits are:

### Developer account (the part only Adi can do)

- Register at <https://storedeveloper.microsoft.com> → *Get started
  for free* → **Individual developer**. In the current onboarding flow
  there is **no registration fee** for individual or company accounts
  (the old $19/$99 fees only appear if you start from the legacy
  Partner Center/Xbox/Visual Studio entry points — if you see a fee,
  back out and start from storedeveloper.microsoft.com).
- Individual accounts sign in with a **personal Microsoft account**
  (not a work/school account) and verify identity with a
  government-issued ID plus a selfie, usually on a phone. The account
  publishes under your own name. A company account additionally needs
  a registered business and manual verification.
- A **free app needs no tax forms and no payout profile**. Those are
  only required for paid apps or in-app purchases.
- Nobody else can do this step for you: it is tied to your legal
  identity, and the resulting Partner Center account owns the app
  name, identity values, and every future update.

### Submission steps

1. Partner Center → Apps and games → **New product → MSIX or PWA app**
   → reserve the name (must be unique in the Store; an unused
   reservation expires after about 3 months).
2. Copy the three identity values from **Product management → Product
   identity** and build the unsigned MSIX with them (see "Identity
   placeholders" above), or set the three `MSIX_*` repository
   variables so the release workflow produces the Store-ready package.
3. Start the submission: category (Music), pricing (**Free**) and
   markets, age-rating questionnaire, Store listing (description,
   at least one screenshot — `docs/screenshots/` has current ones —
   icon, support contact), and a **privacy policy URL**.
4. Upload the unsigned `.msix`, fix anything the automated
   pre-certification flags, add notes for certification (including
   why `runFullTrust` is needed: full-trust desktop-bridge Win32 app),
   and submit. Certification is automated checks plus human review;
   Microsoft says up to about 3 business days, longer if it bounces.
5. Every update is a new submission with a higher version; Store users
   then update through the Store, not through GitHub.

### Limits and risks specific to AdiPlay

- **Content rights (highest risk).** AdiPlay streams and downloads
  music from a third-party catalog without ads or an account. Store
  policy requires that an app not infringe intellectual-property
  rights or facilitate doing so, and reviewers do test streaming and
  downloads. A rejection on this ground is a real possibility that no
  packaging change can fix; be ready to explain the app's legitimate
  purpose in the certification notes, and accept that Microsoft may
  still say no. The GitHub/MSI distribution route has no such gate.
- **The built-in GitHub self-updater must be disabled in the Store
  build.** Store apps are updated by the Store; a packaged app also
  cannot replace its own executable. Before submitting, the app needs
  a code change that detects it is running with package identity
  (for example via `GetCurrentPackageFullName`) and skips the update
  check/download in that case. This is deliberately not done in the
  packaging files.
- **Privacy policy.** The app makes network requests to streaming,
  lyrics, and update services, so a privacy policy URL is effectively
  required even though the library is stored locally. A short page
  (for example `PRIVACY.md` in this repo, linked raw or via GitHub
  Pages) stating what is sent where is enough; it must be accurate.
- **Age rating.** Streamed third-party content usually means answering
  the questionnaire for user-generated/online content, which can push
  the rating up. Answer honestly; a wrong rating is a rejection cause.
- **Identity is permanent.** Once published, the package identity and
  publisher cannot change; keep the Microsoft account and Partner
  Center access safe, or updates become impossible.
- **x64 / Windows 10 1809+ only**, matching the manifest. No ARM64
  package is built today.
- **Alternative route — MSI/EXE submission:** the Store also accepts
  unpackaged MSI/EXE installers hosted on a versioned HTTPS URL with
  silent install/uninstall switches. Unlike MSIX, that route requires
  the installer to be **code-signed with a trusted certificate**
  (a paid purchase), so the MSIX route above is the cheaper one.

## Code signing (NSIS/MSI/EXE)

The GitHub-downloadable EXE, NSIS setup, and MSI are currently
unsigned, so SmartScreen warns on first run ("More info → Run
anyway"). Removing that warning needs a code-signing certificate
(OV/EV or Azure Trusted Signing, all paid, identity-verified) and
signing the EXE, setup, and MSI in the release workflow. That is a
purchasing decision, not a code change; the workflow is structured so
a signing step can be added after each build step. The Store MSIX
never needs it (Microsoft signs it).

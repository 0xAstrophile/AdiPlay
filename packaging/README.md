# AdiPlay-Native packaging

| Path | What it is |
| --- | --- |
| `wix/AdiPlay.wxs` | WiX v4/v5 source for the per-user MSI installer (Windows, license wizard) |
| `wix/AdiPlay.v3.wxs` | WiX v3-schema twin of the same MSI, buildable on Linux with wixl (no wizard) |
| `wix/License.rtf` | MIT license shown by the MSI wizard |
| `msix/AppxManifest.xml` | MSIX manifest (full-trust desktop bridge; identity values are placeholders until Partner Center assigns them) |
| `msix/Assets/` | Store/tile logo PNGs (all scale + target-size variants) |
| `msix/generate-assets.py` | Regenerates `msix/Assets/` from `assets/logo-mark.png` |
| `build-msi.ps1` | Builds `dist\AdiPlay-Native.msi` (Windows + WiX 5.0.2) |
| `build-msi.py` | Builds the same MSI on Linux with wixl/msitools |
| `build-msix.ps1` | Builds `dist\AdiPlay-Native.msix` (Windows SDK makeappx; optional signing) |
| `build-msix.py` | Builds the same unsigned MSIX on any OS, no SDK needed |
| `verify-packages.py` | Structural verification of the MSI/MSIX (version, icons, manifest, block-map hashes) |

Full guide — builds, signing, Microsoft Store submission and its
limits, the GitHub release workflow, and recovering from an Actions
billing lock without paying: [../docs/PACKAGING.md](../docs/PACKAGING.md).

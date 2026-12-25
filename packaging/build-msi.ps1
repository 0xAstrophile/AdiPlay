<#
.SYNOPSIS
  Build dist\AdiPlay-Native.msi with the WiX Toolset (v5).

.DESCRIPTION
  Reads the version from Cargo.toml, then compiles
  packaging\wix\AdiPlay.wxs. Run it from anywhere; paths are resolved
  relative to the repository root (the parent of packaging\).

  One-time tool setup (needs the .NET SDK):
      dotnet tool install --global wix --version 5.0.2
      wix extension add -g WixToolset.UI.wixext/5.0.2

  WiX 5.0.2 is pinned on purpose: WiX v6+ moved to the Open Source
  Maintenance Fee (OSMF) EULA, while v5 stays plain MIT. The .wxs uses
  the v4/v5 schema and builds unchanged with either.

  The MSI is unsigned unless a code-signing certificate is configured;
  see docs\PACKAGING.md ("Code signing").

.EXAMPLE
  pwsh packaging\build-msi.ps1
  pwsh packaging\build-msi.ps1 -ExePath target\x86_64-pc-windows-msvc\release\AdiPlay-Native.exe
#>
[CmdletBinding()]
param(
    [string]$ExePath,
    [string]$OutFile
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot

$cargoToml = Get-Content (Join-Path $root 'Cargo.toml') -Raw
if ($cargoToml -notmatch '(?ms)^\[package\].*?^version\s*=\s*"([^"]+)"') {
    throw 'Could not read the package version from Cargo.toml.'
}
$version = $Matches[1]

if (-not $ExePath) { $ExePath = Join-Path $root 'dist\AdiPlay-Native.exe' }
if (-not (Test-Path $ExePath)) {
    throw "Executable not found: $ExePath. Build it first (cargo build --release --target x86_64-pc-windows-msvc) or pass -ExePath."
}
if (-not $OutFile) { $OutFile = Join-Path $root 'dist\AdiPlay-Native.msi' }
New-Item -ItemType Directory -Force (Split-Path -Parent $OutFile) | Out-Null

$wix = (Get-Command wix -ErrorAction SilentlyContinue).Source
if (-not $wix) {
    $candidate = Join-Path $env:USERPROFILE '.dotnet\tools\wix.exe'
    if (Test-Path $candidate) { $wix = $candidate }
}
if (-not $wix) {
    throw 'wix.exe not found. Install it with: dotnet tool install --global wix --version 5.0.2 ; wix extension add -g WixToolset.UI.wixext/5.0.2'
}

& $wix build (Join-Path $root 'packaging\wix\AdiPlay.wxs') `
    -arch x64 `
    -ext WixToolset.UI.wixext `
    -d "Version=$version" `
    -d "ExePath=$ExePath" `
    -d "IconPath=$(Join-Path $root 'assets\icon.ico')" `
    -d "LicensePath=$(Join-Path $root 'packaging\wix\License.rtf')" `
    -o $OutFile
if ($LASTEXITCODE -ne 0) { throw "wix build failed with exit code $LASTEXITCODE." }
if (-not (Test-Path $OutFile)) { throw "WiX did not produce $OutFile." }

$item = Get-Item $OutFile
Write-Host "Built $($item.FullName) ($($item.Length) bytes, version $version, per-user MSI)"

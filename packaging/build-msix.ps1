<#
.SYNOPSIS
  Build dist\AdiPlay-Native.msix with the Windows SDK (makeappx).

.DESCRIPTION
  Stages AdiPlay-Native.exe + packaging\msix\Assets + a generated
  AppxManifest.xml (version taken from Cargo.toml as X.Y.Z.0) and packs
  them with makeappx.exe from the Windows 10/11 SDK.

  By default the package is UNSIGNED, which is exactly what a Microsoft
  Store submission needs (Microsoft signs it after certification). Pass
  the three Partner Center identity values for a Store build:

      pwsh packaging\build-msix.ps1 `
          -IdentityName "12345AdiPlay.AdiPlay" `
          -Publisher "CN=12345678-1234-1234-1234-1234567890AB" `
          -PublisherDisplayName "AdiPlay"

  For sideloading outside the Store, pass -CertificatePath (a .pfx whose
  subject exactly matches -Publisher) and -CertificatePassword; the
  package is then signed with signtool. The certificate must be trusted
  on the target machine before Windows will install the package.

  No Windows SDK handy? packaging\build-msix.py builds the same unsigned
  package on any OS.

.EXAMPLE
  pwsh packaging\build-msix.ps1
#>
[CmdletBinding()]
param(
    [string]$ExePath,
    [string]$OutFile,
    [string]$IdentityName = 'AdiPlay',
    [string]$Publisher = 'CN=AdiPlay',
    [string]$PublisherDisplayName = 'AdiPlay',
    [string]$CertificatePath,
    [string]$CertificatePassword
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
if (-not $OutFile) { $OutFile = Join-Path $root 'dist\AdiPlay-Native.msix' }
New-Item -ItemType Directory -Force (Split-Path -Parent $OutFile) | Out-Null

function Find-SdkTool([string]$Name) {
    $command = Get-Command $Name -ErrorAction SilentlyContinue
    if ($command) { return $command.Source }
    $kits = "${env:ProgramFiles(x86)}\Windows Kits\10\bin"
    if (Test-Path $kits) {
        $found = Get-ChildItem $kits -Directory |
            Sort-Object Name -Descending |
            ForEach-Object { Join-Path $_.FullName "x64\$Name" } |
            Where-Object { Test-Path $_ } |
            Select-Object -First 1
        if ($found) { return $found }
    }
    return $null
}

$makeappx = Find-SdkTool 'makeappx.exe'
if (-not $makeappx) {
    throw 'makeappx.exe not found. Install the Windows 10/11 SDK, or use packaging\build-msix.py (unsigned package, any OS).'
}

$stage = Join-Path ([System.IO.Path]::GetTempPath()) "adiplay-msix-$([guid]::NewGuid())"
try {
    New-Item -ItemType Directory -Force (Join-Path $stage 'Assets') | Out-Null
    Copy-Item $ExePath (Join-Path $stage 'AdiPlay-Native.exe')
    Copy-Item (Join-Path $root 'packaging\msix\Assets\*.png') (Join-Path $stage 'Assets')

    $manifest = Get-Content (Join-Path $root 'packaging\msix\AppxManifest.xml') -Raw
    $manifest = $manifest -replace '(?s)<!--.*?-->', ''
    $manifest = $manifest -replace '(<Identity[^>]*\bName=")[^"]*(")', "`${1}$IdentityName`${2}"
    $manifest = $manifest -replace '(<Identity[^>]*\bPublisher=")[^"]*(")', "`${1}$Publisher`${2}"
    $manifest = $manifest -replace '(<Identity[^>]*\bVersion=")[^"]*(")', "`${1}$version.0`${2}"
    $manifest = $manifest -replace '(<PublisherDisplayName>)[^<]*(</PublisherDisplayName>)', "`${1}$PublisherDisplayName`${2}"
    Set-Content (Join-Path $stage 'AppxManifest.xml') $manifest -Encoding utf8

    if (Test-Path $OutFile) { Remove-Item $OutFile -Force }
    & $makeappx pack /d $stage /p $OutFile /o
    if ($LASTEXITCODE -ne 0) { throw "makeappx pack failed with exit code $LASTEXITCODE." }
}
finally {
    Remove-Item $stage -Recurse -Force -ErrorAction SilentlyContinue
}

if ($CertificatePath) {
    $signtool = Find-SdkTool 'signtool.exe'
    if (-not $signtool) { throw 'signtool.exe not found (Windows SDK).' }
    $signArgs = @('sign', '/fd', 'SHA256', '/f', $CertificatePath)
    if ($CertificatePassword) { $signArgs += @('/p', $CertificatePassword) }
    $signArgs += $OutFile
    & $signtool @signArgs
    if ($LASTEXITCODE -ne 0) {
        throw "signtool failed with exit code $LASTEXITCODE. The certificate subject must exactly match the manifest Publisher ($Publisher)."
    }
    Write-Host 'Signed for sideloading. Trust the certificate on the target machine before installing.'
}
else {
    Write-Host 'Unsigned package: ready for Microsoft Store submission; sign it before sideloading.'
}

$item = Get-Item $OutFile
Write-Host "Built $($item.FullName) ($($item.Length) bytes, version $version.0, Identity=$IdentityName, Publisher=$Publisher)"

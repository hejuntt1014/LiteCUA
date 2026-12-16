#Requires -Version 7.0
param([switch]$Hermes, [string]$OutputDirectory, [string]$DriverArchive, [string]$Windows10Archive, [string]$LiteDisplaySdk)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
if (!$OutputDirectory) { $OutputDirectory = Join-Path $root $(if ($LiteDisplaySdk) {'artifacts/litedisplay'} else {'dist'}) }
if ($LiteDisplaySdk) { $LiteDisplaySdk = (Resolve-Path -LiteralPath $LiteDisplaySdk).Path }
$dest = (New-Item -ItemType Directory -Path $OutputDirectory -Force).FullName
$cache = (New-Item -ItemType Directory -Path "$root/cache" -Force).FullName
function Import-DriverArchive([string]$Path, [string]$Name, [string]$Digest) {
    if (!$Path) { return }
    $file = (Resolve-Path -LiteralPath $Path).Path
    if ((Get-FileHash -LiteralPath $file).Hash -ne $Digest) { throw "Unexpected driver archive $Name" }
    $target = Join-Path $cache $Name
    if ($file -ne $target) { Copy-Item -LiteralPath $file -Destination $target -Force }
}
Import-DriverArchive $DriverArchive 'VirtualDisplayDriver-x64.Driver.Only.zip' '9238068C6288E05445381E7BFB111D71E1A554D44F5F9293D5156D181C83C066'
Import-DriverArchive $Windows10Archive 'Signed-Driver-v24.12.24-x64.zip' 'F93E7CE3D640C83C419B1B72D2C83B2D8E34D83E8B7BA11F3328A40D2DA82FA4'
& "$PSScriptRoot/prepare.ps1" -DisplayOnly
$build = @('build','--locked','--release','--target','x86_64-pc-windows-msvc','--target-dir',"$root/native/target")
if ($Hermes) { $build += '--features','hermes' }
Push-Location "$root/native"
try {
    if ($LiteDisplaySdk) {
        # Keep the regular checkout buildable without an unpublished sibling crate.
        $stage = Join-Path $root 'native/target/litedisplay'
        $manifest = & "$PSScriptRoot/litedisplay-manifest.ps1" -Sdk $LiteDisplaySdk -Stage $stage
        $build += '--manifest-path',$manifest,'--features','litedisplay'
    }
    cargo @build
    if ($LASTEXITCODE) { throw 'Native desktop control build failed.' }
    $name = if ($Hermes) { 'lite-control.exe' } else { 'LiteCUA.exe' }
    Copy-Item -LiteralPath "$root/native/target/x86_64-pc-windows-msvc/release/LiteCUA.exe" -Destination (Join-Path $dest $name) -Force
    $digest = Get-FileHash -LiteralPath (Join-Path $dest $name)
    if ($LiteDisplaySdk) {
        Copy-Item -LiteralPath "$LiteDisplaySdk/LICENSE" -Destination "$dest/LiteDisplay-LICENSE.txt" -Force
    }
    if ($Hermes) {
        Copy-Item -LiteralPath "$root/work-screen/VirtualDrivers-LICENSE.txt" -Destination $dest -Force
        Copy-Item -LiteralPath "$root/LICENSE" -Destination "$dest/LiteCUA-LICENSE.txt" -Force
        Copy-Item -LiteralPath "$root/THIRD_PARTY_NOTICES.md" -Destination "$dest/LiteCUA-notices.txt" -Force
    } else {
        Set-Content -LiteralPath "$dest/SHA256SUMS.txt" -Value "$($digest.Hash.ToLowerInvariant())  LiteCUA.exe" -Encoding ascii
    }
    $digest
} finally { Pop-Location }

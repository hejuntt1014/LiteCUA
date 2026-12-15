#Requires -Version 7.0
param([switch]$DisplayOnly)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$cache = Join-Path $root 'cache'
New-Item -ItemType Directory -Path "$cache/notices" -Force | Out-Null
function Get-VerifiedArchive([string]$name, [string]$uri, [string]$expected) {
    $path = Join-Path $cache $name
    if (!(Test-Path -LiteralPath $path)) {
        $file = "$path.$([guid]::NewGuid().ToString('N')).download"
        Invoke-WebRequest -Uri $uri -OutFile $file -MaximumRetryCount 3
        if ((Get-FileHash -LiteralPath $file).Hash -ne $expected) { throw "Unexpected download: $name" }
        Move-Item -LiteralPath $file -Destination $path
    }
    if ((Get-FileHash -LiteralPath $path).Hash -ne $expected) { throw "Invalid SHA256: $path" }
}
$releases = 'https://github.com/VirtualDrivers/Virtual-Display-Driver/releases/download'
Get-VerifiedArchive 'VirtualDisplayDriver-x64.Driver.Only.zip' "$releases/26.12.3/VirtualDisplayDriver-x64.Driver.Only.zip" '9238068C6288E05445381E7BFB111D71E1A554D44F5F9293D5156D181C83C066'
Get-VerifiedArchive 'Signed-Driver-v24.12.24-x64.zip' "$releases/24.12.24/Signed-Driver-v24.12.24-x64.zip" 'F93E7CE3D640C83C419B1B72D2C83B2D8E34D83E8B7BA11F3328A40D2DA82FA4'
if ($DisplayOnly) { return }
Copy-Item "$root/assets/tabler/LICENSE" "$cache/notices/Tabler-LICENSE.txt" -Force
Copy-Item "$root/assets/codicon/LICENSE" "$cache/notices/Codicon-LICENSE.txt" -Force
Copy-Item "$root/assets/codicon/NOTICE" "$cache/notices/Codicon-NOTICE.txt" -Force

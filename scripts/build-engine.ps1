#Requires -Version 7.0
# Compatibility payload for Hermes Desktop Lite. Does not install the app.
param([string]$Output = (Join-Path $PSScriptRoot '..\artifacts\work-screen-x64.zip'))
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$dest = Join-Path $root 'artifacts\engine'
& "$PSScriptRoot/prepare.ps1" -DisplayOnly
dotnet publish "$root/work-screen/LiteControl.csproj" -c Release -o $dest --self-contained false -p:DebugType=None -p:ContinuousIntegrationBuild=true
if ($LASTEXITCODE) { throw 'Engine build failed' }
Copy-Item "$root/cache/VirtualDisplayDriver-x64.Driver.Only.zip","$root/cache/Signed-Driver-v24.12.24-x64.zip","$root/work-screen/VirtualDrivers-LICENSE.txt" $dest -Force
$archive=[IO.Path]::GetFullPath($Output)
New-Item -ItemType Directory -Path (Split-Path $archive -Parent) -Force|Out-Null
$files='lite-control.exe','lite-control.dll','lite-control.runtimeconfig.json','lite-control.deps.json','VirtualDisplayDriver-x64.Driver.Only.zip','Signed-Driver-v24.12.24-x64.zip','VirtualDrivers-LICENSE.txt'
$temp="$archive.$([Guid]::NewGuid().ToString('N')).tmp"
$zip=[IO.Compression.ZipFile]::Open($temp,'Create')
try {
    foreach ($name in $files) {
        $entry=$zip.CreateEntry($name)
        $entry.LastWriteTime=[DateTimeOffset]::new(2026,1,1,0,0,0,[TimeSpan]::Zero)
        $stream=$entry.Open()
        try { $stream.Write([IO.File]::ReadAllBytes((Join-Path $dest $name))) } finally { $stream.Dispose() }
    }
} finally { $zip.Dispose() }
Move-Item -LiteralPath $temp -Destination $archive -Force
Get-FileHash -LiteralPath $archive

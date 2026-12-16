#Requires -Version 7.0
param([string]$Output = (Join-Path $PSScriptRoot '../artifacts/work-screen-x64.zip'),
    [string]$Destination = (Join-Path $PSScriptRoot '../artifacts/engine'),
    [string]$DriverArchive, [string]$Windows10Archive, [string]$LiteDisplaySdk)
$ErrorActionPreference = 'Stop'
$dest = (New-Item -ItemType Directory -Path $Destination -Force).FullName
$bundle = [IO.Path]::GetFullPath($Output)
New-Item -ItemType Directory -Path (Split-Path $bundle -Parent) -Force | Out-Null
& "$PSScriptRoot/build.ps1" -Hermes -OutputDirectory $dest -DriverArchive $DriverArchive -Windows10Archive $Windows10Archive -LiteDisplaySdk $LiteDisplaySdk
if ($LASTEXITCODE) { throw 'Control engine build failed' }
$temporary = "$bundle.$([guid]::NewGuid().ToString('N')).zip"
$out = [IO.Compression.ZipFile]::Open($temporary,[IO.Compression.ZipArchiveMode]::Create)
try {
    $files = @('lite-control.exe','VirtualDrivers-LICENSE.txt','LiteCUA-LICENSE.txt','LiteCUA-notices.txt')
    if ($LiteDisplaySdk) { $files += 'LiteDisplay-LICENSE.txt' }
    foreach ($file in $files) {
        $entry = $out.CreateEntry($file)
        $entry.LastWriteTime = [DateTimeOffset]::new(2026,1,1,0,0,0,[TimeSpan]::Zero)
        $stream = $entry.Open()
        try { $stream.Write([IO.File]::ReadAllBytes((Join-Path $dest $file))) } finally { $stream.Dispose() }
    }
} finally { $out.Dispose() }
Move-Item -LiteralPath $temporary -Destination $bundle -Force
Get-FileHash -LiteralPath $bundle

#Requires -Version 7.0
param([switch]$FrameworkDependent)
$ErrorActionPreference = 'Stop'
$root=Split-Path $PSScriptRoot -Parent
$env:DOTNET_CLI_TELEMETRY_OPTOUT='1'
& "$PSScriptRoot/prepare.ps1"
dotnet restore "$root/src/LiteCUA.csproj" -r win-x64 -p:PublishSingleFile=true -p:SelfContained=true
if ($LASTEXITCODE) { throw 'Runtime restore failed' }
$packages = Get-Content -Raw "$root/src/obj/project.assets.json" | ConvertFrom-Json
$deps = $packages.project.frameworks.PSObject.Properties.Value.downloadDependencies
foreach ($name in 'Microsoft.NETCore.App.Runtime.win-x64', 'Microsoft.WindowsDesktop.App.Runtime.win-x64') {
    $version = ($deps | Where-Object name -eq $name | Select-Object -First 1).version.Trim('[',']').Split(',')[0]
    $pack = Join-Path $packages.project.restore.packagesPath "$($name.ToLowerInvariant())/$version"
    Get-ChildItem $pack -File | Where-Object Name -Match '^LICENSE|^THIRD-PARTY-NOTICES' | ForEach-Object {
        Copy-Item -LiteralPath $_.FullName -Destination "$root/cache/notices/$name-$($_.Name).txt" -Force
    }
}
$extra = if ($FrameworkDependent) { @('--self-contained','false') } else {
    @('--self-contained','true','-p:IncludeNativeLibrariesForSelfExtract=true','-p:EnableCompressionInSingleFile=true')
}
dotnet publish "$root/src/LiteCUA.csproj" -r win-x64 -c Release @extra -p:PublishSingleFile=true -p:DebugType=None -p:ContinuousIntegrationBuild=true -o "$root/dist"
if ($LASTEXITCODE) { throw 'LiteCUA build failed' }
$digest = Get-FileHash -LiteralPath "$root/dist/LiteCUA.exe" -Algorithm SHA256
Set-Content -LiteralPath "$root/dist/SHA256SUMS.txt" -Value "$($digest.Hash.ToLowerInvariant())  LiteCUA.exe" -Encoding ascii
$digest

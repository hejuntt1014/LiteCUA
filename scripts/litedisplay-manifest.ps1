#Requires -Version 7.0
param([Parameter(Mandatory)][string]$Sdk, [Parameter(Mandatory)][string]$Stage)
$ErrorActionPreference = 'Stop'
$native = (Resolve-Path "$PSScriptRoot/../native").Path
$sdkPath = $Sdk.Replace('\','/')
if ($sdkPath.Contains("'") -or !(Test-Path -LiteralPath "$Sdk/src/lib.rs")) { throw 'Invalid LiteDisplay SDK path' }
$package = Join-Path $Stage 'native'
[void](New-Item -ItemType Directory -Force $package,"$Stage/assets")
Copy-Item "$native/../assets/litecua.ico" "$Stage/assets/" -Force
Copy-Item "$native/app.rc","$native/build.rs" $package -Force
Copy-Item "$Sdk/LICENSE" "$package/LiteDisplay-LICENSE.txt" -Force
$toml = Get-Content "$native/Cargo.toml" -Raw
$toml = $toml.Replace('path = "src/main.rs"', 'path = "../../../src/main.rs"')
$toml = $toml.Replace('[features]', "[features]`nlitedisplay = ['dep:litedisplay']")
$toml += "`n[dependencies.litedisplay]`nversion = '=0.7.0'`npath = '$sdkPath'`noptional = true`n"
$manifest = Join-Path $package 'Cargo.toml'
if (!(Test-Path $manifest) -or (Get-Content $manifest -Raw) -cne $toml) {
    [IO.File]::WriteAllText($manifest, $toml)
}
Copy-Item "$native/Cargo.litedisplay.lock" "$package/Cargo.lock" -Force
$manifest

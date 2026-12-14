#Requires -Version 5.1
[CmdletBinding()]
param(
    [ValidateSet('codex','claude','opencode','dsh','detected','all')]
    [string] $Client = 'detected',
    [ValidatePattern('^v[0-9]+\.[0-9]+\.[0-9]+(?:-[a-zA-Z0-9.-]+)?$')]
    [string] $Version,
    [switch] $InstallDriver,
    [switch] $DryRun,
    [string] $HomeDirectory
)
$ErrorActionPreference = 'Stop'
if ([Environment]::OSVersion.Platform -ne 'Win32NT' -or ![Environment]::Is64BitOperatingSystem -or
    ($env:PROCESSOR_ARCHITECTURE -ne 'AMD64' -and $env:PROCESSOR_ARCHITEW6432 -ne 'AMD64')) {
    throw 'LiteCUA requires Windows x64.'
}
if ($HomeDirectory -and (![IO.Path]::IsPathRooted($HomeDirectory) -or $InstallDriver)) {
    throw 'Use an absolute test home without -InstallDriver.'
}
$repo = 'hejuntt1014/LiteCUA'
$api = "https://api.github.com/repos/$repo/releases"
$headers = @{ Accept='application/vnd.github+json'; 'User-Agent'='LiteCUA-Setup' }
if ($Version) {
    $release = Invoke-RestMethod -Uri "$api/tags/$Version" -Headers $headers
} else {
    # GitHub's latest endpoint omits prereleases.
    $releases = Invoke-RestMethod -Uri "$($api)?per_page=30" -Headers $headers
    $release = $releases | Where-Object { !$_.draft -and $_.assets.name -contains 'LiteCUA.exe' } |
        Sort-Object published_at -Descending | Select-Object -First 1
}
$tag = $release.tag_name
if (!$tag -or $tag -notmatch '^v[0-9]+\.[0-9]+\.[0-9]+(?:-[a-zA-Z0-9.-]+)?$' -or ($Version -and $tag -ne $Version)) {
    throw 'No matching LiteCUA release found.'
}
$asset = @($release.assets | Where-Object { $_.name -eq 'LiteCUA.exe' })
if ($asset.Count -ne 1 -or $asset[0].digest -notmatch '^sha256:[a-fA-F0-9]{64}$') {
    throw "Missing release digest for $tag."
}
$expected = $asset[0].digest.Substring(7)
$folder = Join-Path ([IO.Path]::GetTempPath()) ('litecua-' + [Guid]::NewGuid().ToString('N'))
$exe = Join-Path $folder 'LiteCUA.exe'
New-Item -ItemType Directory -Path $folder -ErrorAction Stop | Out-Null
try {
    Write-Host "LiteCUA $tag  /  $Client"
    $ProgressPreference = 'SilentlyContinue'
    Invoke-WebRequest -Uri "https://github.com/$repo/releases/download/$tag/LiteCUA.exe" -OutFile $exe -UseBasicParsing
    if ((Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash -ne $expected) {
        throw 'Download verification failed. No program was run.'
    }
    $options = @('install',$Client.ToLowerInvariant())
    if ($DryRun) { $options += '--dry-run' }
    if ($HomeDirectory) { $options += @('--home',[IO.Path]::GetFullPath($HomeDirectory)) }
    $output = & $exe @options
    $code = $LASTEXITCODE
    $result = $output | ConvertFrom-Json
    if ($code -ne 0 -or !$result.ok) { throw ($output -join [Environment]::NewLine) }
    foreach ($row in $result.results) { Write-Host "$($row.client)  $($row.status)  $($row.config)" }
    if (!$DryRun -and $InstallDriver) {
        $status = & $exe status | ConvertFrom-Json
        if ($LASTEXITCODE -ne 0 -or !$status.ok) { throw 'Cannot determine display driver status.' }
        if (!$status.driver_installed) {
            & $exe driver-install
            if ($LASTEXITCODE -ne 0) { throw 'Client configured. Display driver setup did not finish.' }
        }
    }
    if (!$DryRun) { Write-Host "Restart the client and open a new chat.  $($result.executable)" }
} finally {
    if (Test-Path -LiteralPath $exe) { Remove-Item -LiteralPath $exe -Force }
    Remove-Item -LiteralPath $folder -Force
}

#Requires -Version 7.0
param([string]$Bin = (Join-Path $PSScriptRoot '..\dist\LiteCUA.exe'))
$ErrorActionPreference = 'Stop'
$exe = (Resolve-Path $Bin).Path
$homeDir = (New-Item -ItemType Directory (Join-Path ([IO.Path]::GetTempPath()) ("LiteCUA 安装 test " + [guid]::NewGuid().ToString('N')))).FullName
function Assert-Install($ok, [string]$message) {
    if (!$ok) { throw "FAIL $message" }
    Write-Host "PASS $message"
}
function Test-Command([bool]$success) {
    $out = & $exe @args --home $homeDir
    if (($LASTEXITCODE -eq 0) -ne $success) { throw "Unexpected exit code: $out" }
    $out | ConvertFrom-Json
}
$codex="$homeDir\.codex\config.toml"
$claude="$homeDir\.claude.json"
$open="$homeDir\.config\opencode\opencode.jsonc"
$dsh="$homeDir\.dsh\cordis.patch.yml"
$shared="$homeDir\.agents\skills\litecua\SKILL.md"
$private="$homeDir\.claude\skills\litecua\SKILL.md"
try {
    $plan=Test-Command $true install all --dry-run
    Assert-Install ($plan.dry_run -and $plan.results.Count -eq 4 -and !(Get-ChildItem -Force $homeDir)) 'dry-run writes nothing'
    foreach ($p in $open,$dsh,$codex) { New-Item -Type Directory -Path (Split-Path $p) -Force|Out-Null }
    Set-Content $codex @('# 保留','model = "test"','[mcp_servers.other]','command = "tool"') -Encoding utf8BOM
    Set-Content $claude '{"prefs":{"font":"日本語"},"mcpServers":{"other":{"command":"example"}}}'
    Set-Content $open @('// keep','{"mcp":{"servers":{/* config */"other":{"type":"local","command":["example"]},}},}')
    Set-Content $dsh @('# existing patch','[]')
    $r=Test-Command $true install detected
    Assert-Install ($r.results.Count -eq 4 -and (Test-Path $shared) -and (Test-Path $private)) 'four connections and shared skill roots'
    $files=@($codex,$claude,$open,$dsh,$shared,$private)
    $hash=(Get-FileHash -LiteralPath $files).Hash -join ':'
    $null=Test-Command $true install all
    $null=Test-Command $true update all
    Assert-Install ($hash -eq ((Get-FileHash -LiteralPath $files).Hash -join ':')) 'repeated install and update are idempotent'
    Assert-Install ((Get-Content $open -Raw|ConvertFrom-Json).mcp.servers.litecua.command[1] -eq 'mcp' -and
        (Get-Content $open -Raw).Contains('/* config */')) 'OpenCode nested JSONC and comments'
    $manifest=Get-Content $claude -Raw|ConvertFrom-Json
    Assert-Install ($manifest.prefs.font -eq '日本語' -and $manifest.mcpServers.other.command -eq 'example') 'Claude settings preserved'
    Assert-Install ((Get-Content $codex -Raw).Contains('mcp_servers.other') -and (Get-Content $dsh -Raw).Contains('serverName: litecua')) 'TOML and Cordis patch'
    Assert-Install ((& $r.executable help|ConvertFrom-Json).name -eq 'LiteCUA') 'installed exe runs from a Unicode path'
    $null=Test-Command $true uninstall codex
    Assert-Install ((Test-Path $shared) -and !(Get-Content $codex -Raw).Contains('litecua')) 'uninstall keeps other clients working'
    Add-Content $private '# User customization'
    $null=Test-Command $false update claude
    $null=Test-Command $true uninstall all
    Assert-Install ((Get-Content $private -Raw).Contains('# User customization') -and !(Test-Path $shared)) 'customized skill retained'
    Assert-Install ((Get-Content $open -Raw|ConvertFrom-Json).mcp.servers.other.type -eq 'local' -and !(Get-Content $open -Raw).Contains('litecua') -and (Get-Content $dsh -Raw).Contains('# existing patch')) 'own registrations removed'
    Set-Content $open '{"mcp":{"other":{"command":["example"],"type":"local"}}}'
    $null=Test-Command $true install opencode
    Assert-Install ((Get-Content $open -Raw|ConvertFrom-Json).mcp.litecua.type -eq 'local') 'OpenCode flat config'
    $custom='{"mcp":{"litecua":{"command":["custom"]}}}'
    Set-Content $open $custom -NoNewline
    $null=Test-Command $false uninstall opencode
    Assert-Install ((Get-Content $open -Raw) -eq $custom) 'foreign command preserved'
    $remaining=(Test-Command $true clients).clients | Where-Object installed
    Assert-Install ($remaining.Count -eq 1 -and $remaining.name -eq 'opencode') 'conflict leaves original installation record intact'
} finally {
    $expectedRoot = [IO.Path]::GetFullPath([IO.Path]::GetTempPath())
    $resolved = (Resolve-Path -LiteralPath $homeDir).Path
    if ($resolved.StartsWith($expectedRoot,[StringComparison]::OrdinalIgnoreCase) -and (Split-Path $resolved -Leaf) -match '^LiteCUA 安装 test [a-f0-9]{32}$') {
        Remove-Item -LiteralPath $resolved -Recurse -Force
    }
}

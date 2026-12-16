#Requires -Version 7.0
# Interactive Windows 11 x64. Moves the primary cursor within a dedicated
# test window while a single drag is in progress on a new Paint bitmap.
param([ValidateSet('suppressed', 'native', 'cancel','partial','press')][string]$Scenario = 'suppressed',
      [string]$EnginePath)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path "$PSScriptRoot/../..").Path
$folder = (New-Item -ItemType Directory -Path "$root/artifacts/pad-probe" -Force).FullName
$engine = Join-Path $folder 'LiteCUA.exe'
$session = "nativepad-$([guid]::NewGuid().ToString('N'))"
$log = Join-Path $folder "$session.txt"
$picture = Join-Path $folder "$session.bmp"
if (Get-Process LiteCUA,PadProbe -ErrorAction SilentlyContinue) {throw 'A controller is already running.'}
if (Get-CimInstance Win32_Process -Filter "Name='lite-control.exe'" | Where-Object { $_.CommandLine -match ' --worker( |$)' }) {throw 'A workspace is already running.'}
dotnet build "$PSScriptRoot/PadProbe.csproj" -c Release -o "$folder/probe"
if ($LASTEXITCODE) {throw 'Probe build failed.'}
if ($EnginePath) {
    $engine = (Resolve-Path -LiteralPath $EnginePath).Path
} else {
    Push-Location "$root/native"
    try {
        cargo build --locked --release --target x86_64-pc-windows-msvc --target-dir target --features pad-lab
        if ($LASTEXITCODE) {throw 'Engine build failed.'}
        Copy-Item -LiteralPath 'target/x86_64-pc-windows-msvc/release/LiteCUA.exe' -Destination $engine -Force
    } finally {Pop-Location}
}

function Invoke-PadController {
    $result = & $engine @args --session $session | ConvertFrom-Json -Depth 40
    if (!$result.ok) {throw "$($result.code) $($result.message)"}
    $result
}
$bmp = [Drawing.Bitmap]::new(780,620)
$g = [Drawing.Graphics]::FromImage($bmp)
try {
    $g.Clear([Drawing.Color]::White)
    $bmp.Save($picture,[Drawing.Imaging.ImageFormat]::Bmp)
} finally {$g.Dispose(); $bmp.Dispose()}
Start-Process -FilePath mspaint.exe -ArgumentList ('"'+$picture+'"') -WindowStyle Normal
for ($i=0; $i -lt 60; $i++) {
    Start-Sleep -Milliseconds 140
    $paint = Get-Process mspaint -ErrorAction SilentlyContinue | Where-Object {$_.MainWindowTitle.Contains("$session.bmp")}
    if ($paint.MainWindowHandle) {break}
}
if (!$paint.MainWindowHandle) {throw 'Test canvas unavailable.'}
$win = [long]$paint.MainWindowHandle
$end = [Threading.EventWaitHandle]::new($false,[Threading.EventResetMode]::ManualReset,"Local\HermesLite-End-$session")
$closed = [Threading.EventWaitHandle]::new($true,[Threading.EventResetMode]::ManualReset,"Local\HermesLite-Closed-$session")
try {
    $null = Invoke-PadController start --virtual --owner-pid $PID
    $null = Invoke-PadController move --window $win --pid $paint.Id --display virtual --fit
    if ($EnginePath -and [IO.Path]::GetFileName($engine) -eq 'lite-control.exe') {
        $viewer = [Diagnostics.ProcessStartInfo]::new($engine,"--lite-watch $session preview")
        $viewer.UseShellExecute = $false
        $viewer.CreateNoWindow = $true
        $viewer.Environment["LITE_CONTROL_SESSION"] = $session
        $viewer.RedirectStandardOutput = $true
        $view = [Diagnostics.Process]::Start($viewer)
        $draining = $view.StandardOutput.ReadToEndAsync()
    }
    Start-Sleep -Milliseconds 700
    $probe = Start-Process -FilePath "$folder/probe/PadProbe.exe" -WindowStyle Normal -ArgumentList @('"'+$log+'"',$Scenario) -PassThru
    for ($i=0; $i -lt 100 -and !$probe.HasExited -and !(Test-Path "$log.ready"); $i++) {Start-Sleep -Milliseconds 50}
    if (!(Test-Path "$log.ready")) {
        if (Test-Path $log) {Get-Content -LiteralPath $log}
        throw 'Probe unavailable.'
    }
    $obs = Invoke-PadController capture --window $win --output "$log.png"
    $paint.Refresh()
    if (!$paint.MainWindowTitle.Contains("$session.bmp") -or $paint.MainWindowHandle -ne $win -or $obs.width -lt 1350 -or $obs.height -lt 800) {throw 'Unexpected canvas.'}
    $x = [int]($obs.width/2)+10
    $y = [int]($obs.height/2)
    $path = "M $x $y "+("L $($x+280) $($y+100) L $x $y "*14).Trim()
    $cmd = [Diagnostics.ProcessStartInfo]::new($engine)
    $cmd.UseShellExecute = $false
    $cmd.CreateNoWindow = $true
    $cmd.RedirectStandardOutput = $true
    foreach ($value in @('drag','--session',$session,'--window',"$win",'--revision',$obs.revision,'--path',$path,'--motion-stats')) {
        $cmd.ArgumentList.Add($value)
    }
    # Only the experimental tap / double-tap comparison uses the opt-in test proxy.
    if (!$EnginePath -and $Scenario -eq 'suppressed') {
        $cmd.ArgumentList.Add('--pad-test-pid')
        $cmd.ArgumentList.Add("$($probe.Id)")
    }
    Set-Content "$log.start" 'start'
    $driver = [Diagnostics.Process]::Start($cmd)
    $deadline = (Get-Date).AddSeconds(21)
    while (!$driver.HasExited -and (Get-Date) -lt $deadline) {
        if (($Scenario -eq 'cancel' -and (Test-Path "$log.held")) -or ($probe.HasExited -and $probe.ExitCode)) {
            $null = $end.Set()
            break
        }
        Start-Sleep -Milliseconds 12
    }
    if (!$driver.WaitForExit(3000)) {throw 'Controller timed out.'}
    $reply = $driver.StandardOutput.ReadToEnd() | ConvertFrom-Json -Depth 24
    $reply | ConvertTo-Json -Depth 24 | Set-Content "$log.json"
    if (!$probe.WaitForExit(4000) -or $probe.ExitCode) {throw "Probe failed. $log"}
    Get-Content $log
    $observed = Get-Content $log -Raw
    if ($observed -notmatch 'final release=True' -or $observed.Contains('released=False')) {throw 'Button stuck.'}
    if ($Scenario -eq 'cancel') {
        if ($reply.code -ne 'session_ended' -or $observed -notmatch 'cancel-drag .*moveLoop=1/1') {throw 'Cancellation failed.'}
    } elseif ($Scenario -in 'press','partial') {
        if (!$reply.ok -or $reply.route -ne 'work_contact' -or $observed -notmatch 'press-drag down=1 dbl=0 up=1 .*held=[1-9]' -or $observed -notmatch 'title-press-drag .*titlePress=1 moveLoop=1/1 .*windowDx=[1-9]') {throw 'Physical drag failed.'}
        if ($Scenario -eq 'partial' -and $observed -match 'ours=[1-9]') {throw 'Duplicate press.'}
    } else {
        if (!$reply.ok -or $reply.route -ne 'work_contact' -or $observed -notmatch 'tap2 down=1 dbl=1 up=2') {throw 'Double-click or work contact failed.'}
        if (($Scenario -eq 'native') -ne ($reply.input.touchpad.during.posted -eq 0)) {throw 'Unexpected compensation.'}
        if ([regex]::Matches($observed,'title-.*moveLoop=1/1.*windowDx=[1-9]').Count -ne 2) {throw 'Window drag failed.'}
    }
    "PASS $Scenario $log"
} finally {
    $null = $end.Set()
    $null = $closed.WaitOne(6000)
    if ($view -and !$view.WaitForExit(2500)) { $view.Kill() }
    $end.Dispose()
    $closed.Dispose()
}

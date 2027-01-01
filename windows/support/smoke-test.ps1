# Installs a Toolshed installer the way a double-click would (without the questions), checks that
# the app and the `toolshed` command work, then uninstalls and checks that nothing is left.
# Used on a clean machine: GitHub's Windows runner, Windows Sandbox (support\clean-machine.ps1),
# or this PC.
#
#   support\smoke-test.ps1 -Installer path\to\Toolshed_2.0.0_x64-setup.exe [-KeepInstalled] [-Report out.txt]
#
# The installer closes any Toolshed that is running, as it would for a person.
param(
    [Parameter(Mandatory)] [string] $Installer,
    [switch] $KeepInstalled,
    [string] $Report = ''
)
$ErrorActionPreference = 'Stop'
$failed = 0
$lines = New-Object System.Collections.Generic.List[string]
function Say([string] $text) { $script:lines.Add($text); Write-Host $text }
function Check([string] $what, [bool] $ok, [string] $detail = '') {
    if (-not $ok) { $script:failed++ }
    Say ('{0}  {1}{2}' -f $(if ($ok) { 'ok  ' } else { 'FAIL' }), $what, $(if ($detail) { "  ($detail)" } else { '' }))
}
function Wait-Until([scriptblock] $test, [int] $seconds) {
    $deadline = (Get-Date).AddSeconds($seconds)
    while ((Get-Date) -lt $deadline) { if (& $test) { return $true }; Start-Sleep -Milliseconds 300 }
    return [bool](& $test)
}

$home_ = Join-Path $env:LOCALAPPDATA 'Toolshed'
$app = Join-Path $home_ 'Toolshed.exe'
$cli = Join-Path $home_ 'bin\toolshed.exe'
$shortcut = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\Toolshed.lnk'
$uninstallKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Toolshed'
$work = Join-Path $env:TEMP ("toolshed-smoke-" + [Guid]::NewGuid().ToString('N').Substring(0, 8))
New-Item -ItemType Directory -Force $work | Out-Null

Say "Windows $([Environment]::OSVersion.Version)  $(Get-Date -Format s)"
Say "Installer: $Installer  ($('{0:N1}' -f ((Get-Item $Installer).Length / 1MB)) MB)"
$signature = Get-AuthenticodeSignature $Installer
Say "Code signature: $($signature.Status)"

# Install
$started = Get-Date
$install = Start-Process $Installer -ArgumentList '/S' -PassThru -Wait
Check 'installer exits with 0' ($install.ExitCode -eq 0) "exit $($install.ExitCode), $([int]((Get-Date) - $started).TotalSeconds) s"
Check 'Toolshed.exe is installed' (Test-Path $app) $app
Check 'the toolshed command is installed' (Test-Path $cli)
Check 'the uninstaller is installed' (Test-Path (Join-Path $home_ 'uninstall.exe'))
Check 'the licence and notices are installed' ((Test-Path (Join-Path $home_ 'LICENSE.txt')) -and (Test-Path (Join-Path $home_ 'THIRD-PARTY-NOTICES.txt')))
Check 'there is a Start menu shortcut' (Test-Path $shortcut)
Check 'Windows lists it under Installed apps' (Test-Path $uninstallKey)
Check 'FFmpeg is not inside the installer' (-not (Test-Path (Join-Path $home_ 'bin\ffmpeg.exe')))

# The command
if (Test-Path $cli) {
    $env:TOOLSHED_DATA = Join-Path $work 'data'
    $version = & $cli --version
    Check 'toolshed --version' ($LASTEXITCODE -eq 0) "$version"
    $tools = @(& $cli tools)
    Check 'toolshed tools lists the catalog' ($tools.Count -ge 100) "$($tools.Count) lines"
    Add-Type -AssemblyName System.Drawing
    $picture = Join-Path $work 'sample.png'
    $bitmap = New-Object System.Drawing.Bitmap 640, 480
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    $graphics.Clear([System.Drawing.Color]::SteelBlue)
    $graphics.Dispose()
    $bitmap.Save($picture, [System.Drawing.Imaging.ImageFormat]::Png)
    $bitmap.Dispose()
    $ErrorActionPreference = 'Continue'
    $made = & $cli convert-image --format jpeg $picture 2>&1
    $code = $LASTEXITCODE
    $ErrorActionPreference = 'Stop'
    Check 'toolshed convert-image makes a JPEG' (($code -eq 0) -and (Test-Path (Join-Path $work 'sample.jpg'))) "$made"
}

# The app: start it with its own data folder and wait for the first paint.
if (Test-Path $app) {
    $env:TOOLSHED_DATA = Join-Path $work 'data'
    New-Item -ItemType Directory -Force $env:TOOLSHED_DATA | Out-Null
    [IO.File]::WriteAllText((Join-Path $env:TOOLSHED_DATA 'settings.json'), '{"welcomed":true}')
    $env:TOOLSHED_STARTUP_LOG = Join-Path $work 'startup.log'
    $env:TOOLSHED_BENCH_EXIT = '1'
    $run = Start-Process $app -PassThru
    $exited = $run.WaitForExit(90000)
    if (-not $exited) { Stop-Process -Id $run.Id -Force -ErrorAction SilentlyContinue }
    $log = if (Test-Path $env:TOOLSHED_STARTUP_LOG) { Get-Content $env:TOOLSHED_STARTUP_LOG } else { @() }
    $painted = $log | Where-Object { $_ -like "painted`t*" } | Select-Object -First 1
    Check 'the window opens and paints' ([bool]$painted) $(if ($painted) { "$($painted.Split("`t")[1]) ms after the process started" } else { "no paint within 90 s; exit code $($run.ExitCode); log: $($log -join ' | ')" })
    $env:TOOLSHED_STARTUP_LOG = $null
    $env:TOOLSHED_BENCH_EXIT = $null
}
$env:TOOLSHED_DATA = $null

# Uninstall
if (-not $KeepInstalled -and (Test-Path (Join-Path $home_ 'uninstall.exe'))) {
    Start-Process (Join-Path $home_ 'uninstall.exe') -ArgumentList '/S' -Wait
    # The uninstaller hands over to a copy of itself, so the files go a moment later.
    $gone = Wait-Until { -not (Test-Path $app) } 60
    Check 'uninstall removes the app' $gone
    Check 'uninstall removes the Start menu shortcut' (-not (Test-Path $shortcut))
    Check 'uninstall removes it from Installed apps' (-not (Test-Path $uninstallKey))
    Check 'uninstall removes the link handler' (-not (Test-Path 'HKCU:\Software\Classes\toolshed'))
    $path = [Environment]::GetEnvironmentVariable('Path', 'User')
    Check 'uninstall leaves nothing on PATH' (-not ($path -split ';' | Where-Object { $_ -like "$home_*" }))
}
Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue

Say $(if ($failed) { "$failed check(s) failed." } else { 'All checks passed.' })
if ($Report) { [IO.File]::WriteAllLines($Report, $lines) }
exit $(if ($failed) { 1 } else { 0 })

# Development harness: starts Toolshed with throwaway settings, waits for its window, and saves a
# screenshot of it. Used to check the look of a page without clicking through by hand.
#   support\shot.ps1 -Out shot.png [-Link toolshed://tool/compress-video] [-Files a.mp4,b.mp4] [-Release] [-Keep]
#   -Bin <folder>    helper programs (ffmpeg.exeâ€¦) to use, as TOOLSHED_BIN
#   -Quiet           open behind other windows without taking the keyboard, and read the window's
#                    own pixels (no Mica in the picture). Use this while someone is using the PC.
#   -Theme light     show the page in the light (or dark) theme, whatever Windows is set to
#   -App <file>      run this copy of Toolshed.exe instead of the one in target\
#   -Script <file>   JavaScript to run in the page once it is up (debug builds only); log with
#                    window.__TAURI__.core.invoke('startup_mark', { stage: 'text' })
param(
    [Parameter(Mandatory)] [string] $Out,
    [string] $Link = '',
    [string[]] $Files = @(),
    [switch] $Release,
    [switch] $Keep,
    [int] $Settle = 1500,
    [string] $Bin = '',
    [string] $Script = '',
    [switch] $Quiet,
    [ValidateSet('', 'light', 'dark')] [string] $Theme = '',
    [string] $Data = (Join-Path $env:TEMP 'toolshed-dev-data'),
    # A copy of Toolshed.exe somewhere else (a build you copied aside, or one with no FFmpeg beside it).
    [string] $App = ''
)
$root = Split-Path $PSScriptRoot -Parent
$exe = Join-Path $root ("target\{0}\Toolshed.exe" -f $(if ($Release) { 'release' } else { 'debug' }))
if ($App) { $exe = $App }
if (-not (Test-Path $exe)) { throw "Build first: $exe is missing." }
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class ShotWin {
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
    [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr hwnd, int attr, out RECT rect, int size);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr hwnd, IntPtr hdc, uint flags);
}
'@
[void][ShotWin]::SetProcessDPIAware()
# One run at a time: runs share the screen and the data folder.
$lock = New-Object System.Threading.Mutex($false, 'ToolshedDevShot')
# $held is false when the wait timed out; releasing a lock that isn't held would throw.
$held = $false
try { $held = $lock.WaitOne(120000) } catch [System.Threading.AbandonedMutexException] { $held = $true }
$env:TOOLSHED_DATA = $Data
$env:TOOLSHED_DEV_QUIET = $(if ($Quiet) { '1' } else { $null })
$env:TOOLSHED_STARTUP_LOG = Join-Path $Data 'startup.log'
if ($Bin) { $env:TOOLSHED_BIN = $Bin }
$env:TOOLSHED_DEV_SCRIPT = $Script
$env:TOOLSHED_DEV_THEME = $Theme
New-Item -ItemType Directory -Force $Data | Out-Null
# A new data folder would open on the welcome dialog.
if (-not (Test-Path (Join-Path $Data 'settings.json'))) { [IO.File]::WriteAllText((Join-Path $Data 'settings.json'), '{"welcomed":true}') }
Remove-Item $env:TOOLSHED_STARTUP_LOG -ErrorAction SilentlyContinue
$arguments = @()
if ($Link) { $arguments += $Link }
$arguments += $Files
# Start-Process joins the list with spaces, so a path with a space needs its own quotes.
$arguments = @($arguments | ForEach-Object { if ($_ -match '\s' -and $_ -notmatch '^".*"$') { '"' + $_ + '"' } else { $_ } })
$process = if ($arguments.Count) { Start-Process $exe -ArgumentList $arguments -PassThru } else { Start-Process $exe -PassThru }
$deadline = (Get-Date).AddSeconds(20)
$rect = New-Object ShotWin+RECT
$width = 0; $height = 0
# The first window a WebView2 app owns is a small helper; wait for the real one.
while ($width -lt 200 -and (Get-Date) -lt $deadline) {
    Start-Sleep -Milliseconds 100
    $process.Refresh()
    if ($process.MainWindowHandle -ne [IntPtr]::Zero) {
        [void][ShotWin]::DwmGetWindowAttribute($process.MainWindowHandle, 9, [ref]$rect, 16)
        $width = $rect.Right - $rect.Left; $height = $rect.Bottom - $rect.Top
    }
}
if ($width -lt 200) { Stop-Process -Id $process.Id -Force -ErrorAction SilentlyContinue; if ($held) { $lock.ReleaseMutex() }; throw 'The window never appeared.' }
if (-not $Quiet) { [void][ShotWin]::SetForegroundWindow($process.MainWindowHandle) }
Start-Sleep -Milliseconds $Settle
if ($Quiet) { [void][ShotWin]::GetWindowRect($process.MainWindowHandle, [ref]$rect) } else { [void][ShotWin]::DwmGetWindowAttribute($process.MainWindowHandle, 9, [ref]$rect, 16) }
$width = $rect.Right - $rect.Left; $height = $rect.Bottom - $rect.Top
$bitmap = New-Object System.Drawing.Bitmap $width, $height
$graphics = [System.Drawing.Graphics]::FromImage($bitmap)
if ($Quiet) {
    $hdc = $graphics.GetHdc()
    [void][ShotWin]::PrintWindow($process.MainWindowHandle, $hdc, 2)
    $graphics.ReleaseHdc($hdc)
} else {
    $graphics.CopyFromScreen($rect.Left, $rect.Top, 0, 0, $bitmap.Size)
}
$bitmap.Save($Out, [System.Drawing.Imaging.ImageFormat]::Png)
$graphics.Dispose(); $bitmap.Dispose()
if (-not $Keep) { Stop-Process -Id $process.Id -Force -ErrorAction SilentlyContinue }
if (Test-Path $env:TOOLSHED_STARTUP_LOG) { Get-Content $env:TOOLSHED_STARTUP_LOG }
if ($held) { $lock.ReleaseMutex() }
"$Out  ${width}x${height}"


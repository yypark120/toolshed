# Builds Toolshed for Windows. The counterpart of ..\build.sh.
#   .\build.ps1                    debug build (seconds after a small edit)
#   .\build.ps1 debug -Open        build, then start it
#   .\build.ps1 release            optimized build (minutes: the whole app is recompiled)
#   .\build.ps1 -Install           release build, then install for this user
#   .\build.ps1 -Uninstall         remove what -Install added
#   -Features media,pdf            build only some tool groups while iterating (default: all)
#   -NoFFmpeg                      don't download or copy the bundled FFmpeg (235 MB)
#
# -Install puts the app in %LOCALAPPDATA%\Programs\Toolshed, the `toolshed` command and FFmpeg in
# its bin folder (added to your user PATH), and a shortcut in the Start menu. Nothing needs administrator
# rights. Settings and downloaded models live in %APPDATA%\Toolshed and are left alone.
param(
    [ValidateSet('debug', 'release', '')] [string] $Config = '',
    [switch] $Open,
    [switch] $Install,
    [switch] $Uninstall,
    [string] $Features = 'tools',
    [switch] $NoFFmpeg
)
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot

$home_ = Join-Path $env:LOCALAPPDATA 'Programs\Toolshed'
$bin = Join-Path $home_ 'bin'
$shortcut = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\Toolshed.lnk'

function Set-UserPath([scriptblock] $change) {
    $parts = @([Environment]::GetEnvironmentVariable('Path', 'User') -split ';' | Where-Object { $_ })
    $parts = @(& $change $parts)
    [Environment]::SetEnvironmentVariable('Path', ($parts -join ';'), 'User')
}

if ($Uninstall) {
    Get-Process Toolshed -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$home_*" } | Stop-Process -Force
    Remove-Item $home_ -Recurse -Force -ErrorAction SilentlyContinue
    Remove-Item $shortcut -Force -ErrorAction SilentlyContinue
    Remove-Item (Join-Path $env:APPDATA 'Microsoft\Windows\SendTo\Toolshed.lnk') -Force -ErrorAction SilentlyContinue
    Set-UserPath { param($parts) $parts | Where-Object { $_ -ne $bin } }
    # What the app itself registers: toolshed:// links, sign-in start and the File Explorer menu.
    Remove-Item 'HKCU:\Software\Classes\toolshed' -Recurse -Force -ErrorAction SilentlyContinue
    Remove-Item 'HKCU:\Software\Classes\*\shell\Toolshed' -Recurse -Force -ErrorAction SilentlyContinue
    Remove-Item 'HKCU:\Software\Classes\Directory\shell\Toolshed' -Recurse -Force -ErrorAction SilentlyContinue
    Remove-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' -Name Toolshed -ErrorAction SilentlyContinue
    "Removed Toolshed. Settings and models are still in $(Join-Path $env:APPDATA 'Toolshed')."
    return
}

if (-not $Config) { $Config = if ($Install) { 'release' } else { 'debug' } }
$cargo = @('build', '-p', 'toolshed', '-p', 'toolshed-cli', '--no-default-features', '--features', (($Features -split ',' | ForEach-Object { "toolshed/$_,toolshed-cli/$_" }) -join ','))
if ($Config -eq 'release') { $cargo += '--release' }
# Cargo reports progress on the error stream. With 'Stop', Windows PowerShell 5.1 would end the
# script at the first such line whenever the output is redirected.
$ErrorActionPreference = 'Continue'
& cargo @cargo
$ErrorActionPreference = 'Stop'
if ($LASTEXITCODE) { throw "cargo build failed ($LASTEXITCODE)." }
$out = Join-Path $PSScriptRoot "target\$Config"
# Beside the app, the command line has its own name, so `Toolshed.exe --cli` and `--mcp` find it.
New-Item -ItemType Directory -Force (Join-Path $out 'bin') | Out-Null
Copy-Item (Join-Path $out 'toolshed-cli.exe') (Join-Path $out 'bin\toolshed.exe') -Force
# FFmpeg ships with the app, in bin\ beside it. It is downloaded once into vendor\ffmpeg.
$ffmpeg = Join-Path $PSScriptRoot 'vendor\ffmpeg'
if (-not $NoFFmpeg) {
    & (Join-Path $PSScriptRoot 'support\fetch-ffmpeg.ps1')
    # Only copy what changed: the libraries are about 235 MB.
    & robocopy $ffmpeg (Join-Path $out 'bin') /XF VERSION.txt /NJH /NJS /NFL /NDL /NP | Out-Null
    if ($LASTEXITCODE -ge 8) { throw "Copying FFmpeg failed ($LASTEXITCODE)." }
    $global:LASTEXITCODE = 0
}
"Built $out\Toolshed.exe"

if ($Install) {
    Get-Process Toolshed -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$home_*" } | Stop-Process -Force
    New-Item -ItemType Directory -Force $bin | Out-Null
    Copy-Item (Join-Path $out 'Toolshed.exe') $home_ -Force
    # The command line, and FFmpeg with its licence, from the build's own bin folder.
    & robocopy (Join-Path $out 'bin') $bin /NJH /NJS /NFL /NDL /NP | Out-Null
    if ($LASTEXITCODE -ge 8) { throw "Copying the bin folder failed ($LASTEXITCODE)." }
    $global:LASTEXITCODE = 0
    $shell = New-Object -ComObject WScript.Shell
    $link = $shell.CreateShortcut($shortcut)
    $link.TargetPath = Join-Path $home_ 'Toolshed.exe'
    $link.WorkingDirectory = $home_
    $link.Description = 'Toolshed'
    $link.Save()
    $settingsFile = Join-Path $env:APPDATA 'Toolshed\settings.json'
    $commandOff = $false
    if (Test-Path $settingsFile) {
        try {
            $cfg = Get-Content $settingsFile -Raw | ConvertFrom-Json
            if ($cfg.commandOff -eq $true) { $commandOff = $true }
        } catch {}
    }
    if ($commandOff) {
        "Installed in $home_. PATH left alone (the toolshed command is turned off in Setup)."
    } else {
        Set-UserPath { param($parts) @($parts | Where-Object { $_ -ne $bin }) + $bin }
        "Installed in $home_. New terminals have the toolshed command."
    }
    Start-Process (Join-Path $home_ 'Toolshed.exe')
} elseif ($Open) {
    Start-Process (Join-Path $out 'Toolshed.exe')
}

# Builds what a release is made of, in target\release\bundle\nsis:
#   Toolshed_<version>_x64-setup.exe       the installer people download and double-click
#   Toolshed_<version>_x64-setup.exe.sig   its signature for the in-app updater
#   latest.json                            what the updater reads to learn about this version
#
#   support\package.ps1 [-Notes "What changed"] [-SkipNotices]
#
# Needs: cargo tauri (cargo install tauri-cli --version "^2" --locked), Python 3 for the notices,
# and the updater's private key (made once with `cargo tauri signer generate`; keep it out of the
# repo and back it up: without it, installed copies can never be updated again).
# -Config adds Tauri config on top (a file or JSON text) and -CargoArgs goes to both cargo builds
# (`--no-default-features` builds the shell alone); the update test uses them.
param(
    [string] $Key = (Join-Path $env:USERPROFILE '.tauri\toolshed-updater.key'),
    [string] $Notes = '',
    [string[]] $Config = @(),
    [string[]] $CargoArgs = @(),
    [switch] $SkipNotices
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
# A build server passes the key in TAURI_SIGNING_PRIVATE_KEY instead of a file.
$keyText = $env:TAURI_SIGNING_PRIVATE_KEY
if (-not $keyText -and -not (Test-Path $Key)) { throw "The updater key isn't at $Key. Pass -Key, or make one with: cargo tauri signer generate -w `"$Key`"" }

function Invoke-Step([string] $what, [scriptblock] $run) {
    Write-Host "== $what"
    # cargo writes its progress to stderr, which PowerShell 5.1 would treat as a failure.
    $ErrorActionPreference = 'Continue'
    & $run
    $code = $LASTEXITCODE
    $ErrorActionPreference = 'Stop'
    if ($code) { throw "$what failed ($code)." }
}

Push-Location $root
try {
    Invoke-Step 'Command-line program' { cargo build --release -p toolshed-cli @CargoArgs }
    $stage = Join-Path $root 'target\release\stage\bin'
    New-Item -ItemType Directory -Force $stage | Out-Null
    Copy-Item (Join-Path $root 'target\release\toolshed-cli.exe') (Join-Path $stage 'toolshed.exe') -Force

    if (-not $SkipNotices) { Invoke-Step 'Third-party notices' { python -I (Join-Path $root 'support\gen-notices.py') } }
    if (-not (Test-Path (Join-Path $root 'THIRD-PARTY-NOTICES.txt'))) { throw 'THIRD-PARTY-NOTICES.txt is missing. Run support\gen-notices.py.' }

    $env:TAURI_SIGNING_PRIVATE_KEY = if ($keyText) { $keyText } else { (Get-Content $Key -Raw).Trim() }
    if (-not $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD) { $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = '' }
    $arguments = @('tauri', 'build', '--bundles', 'nsis', '--config', 'tauri.release.conf.json')
    foreach ($extra in $Config) { $arguments += @('--config', $extra) }
    if ($CargoArgs.Count) { $arguments += @('--') + $CargoArgs }
    Push-Location (Join-Path $root 'app')
    try { Invoke-Step 'App and installer' { cargo @arguments } } finally { Pop-Location; $env:TAURI_SIGNING_PRIVATE_KEY = $keyText }

    # Both programs must start on a PC with nothing else installed.
    Invoke-Step 'Checking what the programs need from Windows' {
        python -I (Join-Path $root 'support\pe-imports.py') (Join-Path $root 'target\release\Toolshed.exe') (Join-Path $stage 'toolshed.exe') | Select-String 'not part of Windows'
        if ($LASTEXITCODE -eq 0) { $global:LASTEXITCODE = 0 }
    }

    $out = Join-Path $root 'target\release\bundle\nsis'
    $setup = Get-ChildItem $out -Filter '*-setup.exe' | Sort-Object LastWriteTime | Select-Object -Last 1
    if (-not $setup) { throw "No installer in $out." }
    $signature = "$($setup.FullName).sig"
    if (-not (Test-Path $signature)) { throw 'The installer was built without its update signature.' }
    if ($setup.Name -notmatch '^Toolshed_(?<version>[^_]+)_') { throw "Unexpected installer name: $($setup.Name)" }
    $version = $Matches.version
    $latest = [ordered]@{
        version   = $version
        notes     = $Notes
        pub_date  = (Get-Date).ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ssZ')
        platforms = [ordered]@{
            'windows-x86_64' = [ordered]@{
                signature = (Get-Content $signature -Raw).Trim()
                url       = "https://github.com/yypark120/toolshed/releases/download/windows-v$version/$($setup.Name)"
            }
        }
    }
    [IO.File]::WriteAllText((Join-Path $out 'latest.json'), ($latest | ConvertTo-Json -Depth 5))
    ''
    'Installer:  {0}  ({1:N1} MB)' -f $setup.FullName, ($setup.Length / 1MB)
    'SHA-256:    {0}' -f (Get-FileHash $setup.FullName -Algorithm SHA256).Hash.ToLower()
    'Updater:    {0}' -f (Join-Path $out 'latest.json')
} finally { Pop-Location }

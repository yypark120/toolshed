# Publishes what support\package.ps1 built, on GitHub. This is the one step that other people
# can see, so nothing else runs it: run it yourself when the build has been tested.
#
#   support\release.ps1 -NotesFile ..\docs\release-notes\windows-v2.0.md [-Draft]
#
# It makes two things in the repository's Releases:
#   windows-v<version>   this version: the installer and its update signature
#   windows-latest       a standing release the app's updater reads. Its latest.json is replaced
#                        with this version's, and Toolshed-Setup-x64.exe is always the newest
#                        installer, so one link keeps working:
#                        https://github.com/yypark120/toolshed/releases/download/windows-latest/Toolshed-Setup-x64.exe
# Neither is marked as the repository's "latest release", which stays with the Mac app.
# With -Draft the version's release is made as a draft and windows-latest is left alone, so no
# installed copy is offered the update yet.
#
# Needs the GitHub CLI (gh), signed in, and the commit the build came from pushed to GitHub.
param(
    [Parameter(Mandatory)] [string] $NotesFile,
    [string] $Repo = 'yypark120/toolshed',
    [string] $Target = '',
    [switch] $Draft
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$out = Join-Path $root 'target\release\bundle\nsis'
$latest = Join-Path $out 'latest.json'
if (-not (Test-Path $latest)) { throw 'Nothing to publish. Run support\package.ps1 first.' }
$version = (Get-Content $latest -Raw | ConvertFrom-Json).version
$setup = Join-Path $out "Toolshed_${version}_x64-setup.exe"
foreach ($file in $setup, "$setup.sig", $NotesFile) { if (-not (Test-Path $file)) { throw "Missing: $file" } }
if (-not $Target) { $Target = (git -C $root rev-parse HEAD).Trim() }
git -C $root fetch origin --quiet
if (-not (git -C $root branch -r --contains $Target)) { throw "Commit $Target is not on GitHub yet. Push it first." }

function Invoke-Gh { & gh @args; if ($LASTEXITCODE) { throw "gh $($args -join ' ') failed." } }

$tag = "windows-v$version"
$create = @('release', 'create', $tag, $setup, "$setup.sig", '--repo', $Repo, '--target', $Target, '--title', "Toolshed $version for Windows", '--notes-file', $NotesFile, '--latest=false')
if ($Draft) { $create += '--draft' }
Invoke-Gh @create
if ($Draft) { "Draft made: publish it on GitHub, then run this again without -Draft to point the updater at it."; return }

& gh release view windows-latest --repo $Repo *> $null
if ($LASTEXITCODE) {
    Invoke-Gh release create windows-latest --repo $Repo --target $Target --title 'Toolshed for Windows (newest installer)' --latest=false --notes "Always the newest Windows installer. Toolshed's updater reads ``latest.json`` from here. Versions and their notes are under the ``windows-v`` releases."
}
$stable = Join-Path $out 'Toolshed-Setup-x64.exe'
Copy-Item $setup $stable -Force
Invoke-Gh release upload windows-latest $latest $stable --repo $Repo --clobber
"Published $tag. Download link: https://github.com/$Repo/releases/download/windows-latest/Toolshed-Setup-x64.exe"

# Downloads the FFmpeg that ships inside Toolshed into windows\vendor\ffmpeg (not in git).
# build.ps1 runs this when the folder is missing, then copies it next to the app as bin\.
#
# The build is Gyan Doshi's "full, shared" Windows build of FFmpeg, licensed GPL version 3:
# its LICENSE and README are kept beside the programs and installed with them. Toolshed runs it
# as a separate program and does not link to it. To move to a newer release, change the three
# values below (the checksum is on the release page) and run this with -Force.
param([switch] $Force)
$ErrorActionPreference = 'Stop'
$version = '9.1'
$url = "https://github.com/GyanD/codexffmpeg/releases/download/$version/ffmpeg-$version-full_build-shared.zip"
$sha256 = 'd010a19b78d5eae62dca8d4c7f195acd56dae8ed6fb85f72821edd9437da2898'

$vendor = Join-Path (Split-Path $PSScriptRoot -Parent) 'vendor'
$dest = Join-Path $vendor 'ffmpeg'
$stamp = Join-Path $dest 'VERSION.txt'
if (-not $Force -and (Test-Path $stamp) -and ((Get-Content $stamp -Raw).Trim() -eq "$version $sha256")) {
    "FFmpeg $version is already in $dest"
    return
}
New-Item -ItemType Directory -Force $vendor | Out-Null
$zip = Join-Path $vendor "ffmpeg-$version.zip"
if (-not (Test-Path $zip) -or (Get-FileHash $zip -Algorithm SHA256).Hash -ne $sha256) {
    "Downloading FFmpeg $version (105 MB)..."
    & curl.exe -L --fail --silent --show-error -o $zip $url
    if ($LASTEXITCODE) { throw "The download failed ($LASTEXITCODE)." }
}
if ((Get-FileHash $zip -Algorithm SHA256).Hash -ne $sha256) {
    Remove-Item $zip -Force
    throw 'The downloaded file does not match the expected checksum, so it was deleted.'
}
$unpacked = Join-Path $vendor 'ffmpeg-unpacked'
Remove-Item $unpacked, $dest -Recurse -Force -ErrorAction SilentlyContinue
Expand-Archive $zip $unpacked
$root = Get-ChildItem $unpacked -Directory | Select-Object -First 1
New-Item -ItemType Directory -Force $dest | Out-Null
# The two programs Toolshed runs and the libraries they load. ffplay, headers and docs stay out.
Copy-Item (Join-Path $root.FullName 'bin\ffmpeg.exe'), (Join-Path $root.FullName 'bin\ffprobe.exe') $dest
Copy-Item (Join-Path $root.FullName 'bin\*.dll') $dest
Copy-Item (Join-Path $root.FullName 'LICENSE') (Join-Path $dest 'FFmpeg-LICENSE.txt')
Copy-Item (Join-Path $root.FullName 'README.txt') (Join-Path $dest 'FFmpeg-README.txt')
Remove-Item $unpacked -Recurse -Force
Remove-Item $zip -Force
Set-Content $stamp "$version $sha256" -Encoding ascii
$size = (Get-ChildItem $dest | Measure-Object Length -Sum).Sum
'FFmpeg {0} is in {1} ({2:N0} MB)' -f $version, $dest, ($size / 1MB)

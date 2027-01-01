# Measures how long Toolshed takes to start: the time from the process being created to the first
# page being on screen. The app writes these marks itself when TOOLSHED_STARTUP_LOG is set, and
# exits at "painted" when TOOLSHED_BENCH_EXIT is set.
#   support\bench.ps1 [-Runs 10] [-Debug]
# Build first: .\build.ps1 release
#
# The first run after a build (or a restart) reads the program from disk and is the closest thing
# here to a cold start; a true cold start needs a restart first. Later runs are warm starts.
param([int] $Runs = 10, [switch] $Debug)
$root = Split-Path $PSScriptRoot -Parent
$exe = Join-Path $root ("target\{0}\Toolshed.exe" -f $(if ($Debug) { 'debug' } else { 'release' }))
if (-not (Test-Path $exe)) { throw "Build first: $exe is missing." }
$data = Join-Path $env:TEMP 'toolshed-bench-data'
New-Item -ItemType Directory -Force $data | Out-Null
[IO.File]::WriteAllText((Join-Path $data 'settings.json'), '{"welcomed":true}')
$env:TOOLSHED_DATA = $data
$env:TOOLSHED_STARTUP_LOG = Join-Path $data 'startup.log'
$env:TOOLSHED_BENCH_EXIT = '1'
$env:TOOLSHED_DEV_QUIET = $null
$env:TOOLSHED_DEV_SCRIPT = $null
$painted = @()
for ($i = 1; $i -le $Runs; $i++) {
    Remove-Item $env:TOOLSHED_STARTUP_LOG -ErrorAction SilentlyContinue
    $process = Start-Process $exe -PassThru
    if (-not $process.WaitForExit(20000)) { Stop-Process -Id $process.Id -Force; throw "Run $i never painted." }
    $marks = @{}
    foreach ($line in Get-Content $env:TOOLSHED_STARTUP_LOG) { $name, $age, $rest = $line -split "`t"; $marks[$name] = [int]$age }
    $painted += $marks['painted']
    '{0,2}  window {1,5} ms   painted {2,5} ms' -f $i, $marks['window'], $marks['painted']
}
$warm = @($painted | Select-Object -Skip 1 | Sort-Object)
''
"First run:            $($painted[0]) ms"
if ($warm.Count) { "Later runs (median):  $($warm[[int][math]::Floor(($warm.Count - 1) / 2)]) ms   (fastest $($warm[0]), slowest $($warm[-1]))" }

# Runs support\smoke-test.ps1 on a clean Windows: a Windows Sandbox that has never had Toolshed,
# Rust, the Visual C++ runtime installers or anything else put on it. The sandbox window opens,
# installs, tests and uninstalls by itself, and writes target\clean-machine\report.txt.
#
#   support\clean-machine.ps1 [-Installer path\to\setup.exe]
#
# Windows Sandbox has to be turned on once (Pro, Enterprise and Education editions), from an
# administrator PowerShell, followed by a restart:
#   Enable-WindowsOptionalFeature -Online -FeatureName Containers-DisposableClientVM -All
param([string] $Installer = '')
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
if (-not $Installer) {
    $Installer = (Get-ChildItem (Join-Path $root 'target\release\bundle\nsis') -Filter '*-setup.exe' | Sort-Object LastWriteTime | Select-Object -Last 1).FullName
}
if (-not $Installer -or -not (Test-Path $Installer)) { throw 'No installer. Build one with support\package.ps1, or pass -Installer.' }
$sandbox = Join-Path $env:WINDIR 'System32\WindowsSandbox.exe'
if (-not (Test-Path $sandbox)) { throw 'Windows Sandbox is not turned on. See the top of this script.' }

$share = Join-Path $root 'target\clean-machine'
Remove-Item $share -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $share | Out-Null
Copy-Item $Installer $share
Copy-Item (Join-Path $PSScriptRoot 'smoke-test.ps1') $share
$name = Split-Path $Installer -Leaf
$inside = 'C:\Users\WDAGUtilityAccount\Desktop\toolshed'
$command = "powershell.exe -ExecutionPolicy Bypass -File $inside\smoke-test.ps1 -Installer $inside\$name -Report $inside\report.txt"
$config = @"
<Configuration>
  <Networking>Enable</Networking>
  <MappedFolders>
    <MappedFolder>
      <HostFolder>$share</HostFolder>
      <SandboxFolder>$inside</SandboxFolder>
      <ReadOnly>false</ReadOnly>
    </MappedFolder>
  </MappedFolders>
  <LogonCommand>
    <Command>$command</Command>
  </LogonCommand>
</Configuration>
"@
$wsb = Join-Path $share 'toolshed.wsb'
[IO.File]::WriteAllText($wsb, $config)
Start-Process $sandbox -ArgumentList "`"$wsb`""
"The sandbox is starting. The report appears at $share\report.txt when the test has finished; close the sandbox window after that."

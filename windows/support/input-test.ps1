# Real-input test driver: SendInput mouse and keyboard, window captures and the UI Automation tree
# (what Narrator reads), against one throwaway Toolshed instance of its own.
#
# Dot-source it, then call the functions; the instance is remembered between PowerShell sessions in
# <work>\state.json.
#   . support\input-test.ps1
#   Start-Ts                       # copy of the release build, own data folder
#   Send-Keys 'merge pdf' ; Send-Key Enter
#   Get-TsFocus ; Save-TsShot merge ; Get-TsTree
#   Stop-Ts
#
# Safety: every click, wheel turn and key burst first checks that the foreground window (and, for the
# mouse, the window under the point) belongs to the test instance or to a window this run opened
# (Add-TsWindow). If not, it brings the instance forward once, rechecks, and otherwise throws without
# sending anything.

$script:TsWork = Join-Path $env:TEMP 'toolshed-input-test'
$script:TsState = Join-Path $script:TsWork 'state.json'
Add-Type -AssemblyName System.Drawing, System.Windows.Forms, UIAutomationClient, UIAutomationTypes, WindowsBase
if (-not ('TsIn' -as [type])) {
Add-Type -ReferencedAssemblies System.Drawing @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
public static class TsIn {
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
    [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
    [StructLayout(LayoutKind.Sequential)] struct MOUSEINPUT { public int dx, dy; public uint data, flags, time; public IntPtr extra; }
    [StructLayout(LayoutKind.Sequential)] struct KEYBDINPUT { public ushort vk, scan; public uint flags, time; public IntPtr extra; }
    [StructLayout(LayoutKind.Explicit)] struct UNION { [FieldOffset(0)] public MOUSEINPUT mi; [FieldOffset(0)] public KEYBDINPUT ki; }
    [StructLayout(LayoutKind.Sequential)] struct INPUT { public uint type; public UNION u; }
    [DllImport("user32.dll", SetLastError = true)] static extern uint SendInput(uint n, INPUT[] inputs, int size);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr h);
    [DllImport("user32.dll")] public static extern bool AttachThreadInput(uint a, uint b, bool attach);
    [DllImport("kernel32.dll")] public static extern uint GetCurrentThreadId();
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out int pid);
    [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(POINT p);
    [DllImport("user32.dll")] public static extern IntPtr GetAncestor(IntPtr h, uint flags);
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] public static extern bool GetCursorPos(out POINT p);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr h, int attr, out RECT r, int size);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr hdc, uint flags);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
    [DllImport("user32.dll")] public static extern bool IsZoomed(IntPtr h);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int cmd);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
    delegate bool EnumProc(IntPtr h, IntPtr l);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc f, IntPtr l);
    [DllImport("user32.dll")] static extern short VkKeyScan(char c);
    [DllImport("user32.dll")] static extern uint MapVirtualKey(uint code, uint type);
    [DllImport("user32.dll")] public static extern int GetSystemMetrics(int i);

    [StructLayout(LayoutKind.Sequential)] struct LASTINPUT { public uint size, time; }
    [DllImport("user32.dll")] static extern bool GetLastInputInfo(ref LASTINPUT l);
    public static uint IdleMs() { var l = new LASTINPUT { size = 8 }; GetLastInputInfo(ref l); return unchecked((uint)Environment.TickCount - l.time); }

    public static string Class(IntPtr h) { var s = new StringBuilder(256); GetClassName(h, s, 256); return s.ToString(); }
    public static string Title(IntPtr h) { var s = new StringBuilder(512); GetWindowText(h, s, 512); return s.ToString(); }
    public static int Pid(IntPtr h) { int p; GetWindowThreadProcessId(h, out p); return p; }
    public static IntPtr[] Windows(int pid) {
        var list = new List<IntPtr>();
        EnumWindows(delegate(IntPtr h, IntPtr l) { if (pid == 0 || Pid(h) == pid) list.Add(h); return true; }, IntPtr.Zero);
        return list.ToArray();
    }
    public static bool Force(IntPtr h) {
        int dummy;
        uint me = GetCurrentThreadId(), fg = GetWindowThreadProcessId(GetForegroundWindow(), out dummy);
        bool attached = fg != me && AttachThreadInput(me, fg, true);
        BringWindowToTop(h); SetForegroundWindow(h);
        if (attached) AttachThreadInput(me, fg, false);
        return GetForegroundWindow() == h;
    }
    static void Send(INPUT i) {
        if (SendInput(1, new[] { i }, Marshal.SizeOf(typeof(INPUT))) != 1) throw new Exception("SendInput refused: " + Marshal.GetLastWin32Error());
    }
    public static void Mouse(uint flags, int data) {
        var i = new INPUT { type = 0 }; i.u.mi.flags = flags; i.u.mi.data = unchecked((uint)data); Send(i);
    }
    // A real, injected move (SetCursorPos alone raises no input events for hooks).
    public static void MoveTo(int x, int y) {
        int w = GetSystemMetrics(78), h = GetSystemMetrics(79), left = GetSystemMetrics(76), top = GetSystemMetrics(77);
        var i = new INPUT { type = 0 };
        i.u.mi.flags = 0x0001 | 0x8000 | 0x4000;
        i.u.mi.dx = (int)(((x - left) * 65536L + w - 1) / w); i.u.mi.dy = (int)(((y - top) * 65536L + h - 1) / h);
        Send(i);
    }
    public static void Key(ushort vk, bool up) {
        var i = new INPUT { type = 1 };
        i.u.ki.vk = vk; i.u.ki.scan = (ushort)MapVirtualKey(vk, 0);
        uint flags = up ? 2u : 0u;
        if ((vk >= 0x21 && vk <= 0x2E) || vk == 0x5B || vk == 0x5C || vk == 0xA6) flags |= 1;
        i.u.ki.flags = flags; Send(i);
    }
    public static void Char(char c) {
        short s = VkKeyScan(c);
        if (s == -1 || (s >> 8) > 1) {
            var i = new INPUT { type = 1 }; i.u.ki.scan = c; i.u.ki.flags = 4; Send(i); i.u.ki.flags = 6; Send(i); return;
        }
        bool shift = (s >> 8) == 1;
        if (shift) Key(0x10, false);
        Key((ushort)(s & 0xff), false); Key((ushort)(s & 0xff), true);
        if (shift) Key(0x10, true);
    }
}
'@
}
[void][TsIn]::SetProcessDPIAware()

$script:VK = @{ Enter = 13; Tab = 9; Esc = 27; Space = 32; Up = 38; Down = 40; Left = 37; Right = 39; Backspace = 8; Delete = 46
    Home = 36; End = 35; PageUp = 33; PageDown = 34; Shift = 16; Ctrl = 17; Alt = 18; Win = 0x5B; BrowserBack = 0xA6; F4 = 0x73; F5 = 0x74; Comma = 0xBC; LBracket = 0xDB; Apps = 0x5D; F10 = 0x79 }

function Read-TsState { if (Test-Path $script:TsState) { Get-Content $script:TsState -Raw | ConvertFrom-Json } else { [pscustomobject]@{ pid = 0; windows = @() } } }
function Get-TsPid { [int](Read-TsState).pid }

# The main window of the test instance.
function Get-TsHwnd {
    $p = Get-TsPid
    foreach ($h in [TsIn]::Windows($p)) {
        if ([TsIn]::Class($h) -eq 'Tauri Window' -and [TsIn]::Title($h) -ne 'Toolshed screen picker') { return $h }
    }
    return [IntPtr]::Zero
}

function Start-Ts {
    param([string] $Data = (Join-Path $script:TsWork 'data'), [string[]] $Arguments = @(), [switch] $DebugBuild, [hashtable] $Env = @{}, [switch] $NoCopy)
    $root = Split-Path $PSScriptRoot -Parent
    $dir = Join-Path $script:TsWork $(if ($DebugBuild) { 'app-debug' } else { 'app' })
    if (-not $NoCopy) {
        New-Item -ItemType Directory -Force $dir, $Data | Out-Null
        $from = Join-Path $root $(if ($DebugBuild) { 'target\debug' } else { 'target\release' })
        Copy-Item (Join-Path $from 'Toolshed.exe') $dir -Force
        Copy-Item (Join-Path $from 'bin') $dir -Recurse -Force
    }
    if (-not (Test-Path (Join-Path $Data 'settings.json'))) { [IO.File]::WriteAllText((Join-Path $Data 'settings.json'), '{"welcomed":true}') }
    $env:TOOLSHED_DATA = $Data
    $env:TOOLSHED_STARTUP_LOG = Join-Path $Data 'startup.log'
    foreach ($k in $Env.Keys) { Set-Item "env:$k" $Env[$k] }
    $exe = Join-Path $dir 'Toolshed.exe'
    $proc = if ($Arguments.Count) { Start-Process $exe -ArgumentList $Arguments -PassThru } else { Start-Process $exe -PassThru }
    [pscustomobject]@{ pid = $proc.Id; windows = @() } | ConvertTo-Json | Set-Content $script:TsState -Encoding utf8
    $until = (Get-Date).AddSeconds(25)
    do { Start-Sleep -Milliseconds 100; $h = Get-TsHwnd } while (($h -eq [IntPtr]::Zero -or -not [TsIn]::IsWindowVisible($h)) -and (Get-Date) -lt $until)
    if ($h -eq [IntPtr]::Zero) { throw 'The window never appeared.' }
    Start-Sleep -Milliseconds 1500
    "pid $($proc.Id) hwnd $h"
}

function Stop-Ts { $p = Get-TsPid; if ($p) { Stop-Process -Id $p -Force -ErrorAction SilentlyContinue } }

# A window this run opened itself (Notepad, an Explorer folder, a file dialog) that may receive input.
function Add-TsWindow([IntPtr] $Hwnd) {
    $s = Read-TsState
    $s.windows = @($s.windows) + @([long]$Hwnd)
    $s | ConvertTo-Json | Set-Content $script:TsState -Encoding utf8
}

function Test-TsOwned([IntPtr] $h) {
    if ($h -eq [IntPtr]::Zero) { return $false }
    $p = Get-TsPid
    $rootOwner = [TsIn]::GetAncestor($h, 3)
    if ([TsIn]::Pid($h) -eq $p -or [TsIn]::Pid($rootOwner) -eq $p) { return $true }
    $extra = @((Read-TsState).windows)
    return ($extra -contains [long]$h) -or ($extra -contains [long]$rootOwner) -or ($extra -contains [long][TsIn]::GetAncestor($h, 2))
}

function Assert-TsForeground {
    if (Test-TsOwned ([TsIn]::GetForegroundWindow())) { return }
    # Someone is at the PC: don't take the keyboard in the middle of their typing.
    $until = (Get-Date).AddSeconds(60)
    while ([TsIn]::IdleMs() -lt 4000 -and (Get-Date) -lt $until) { Start-Sleep -Milliseconds 500 }
    if ([TsIn]::IdleMs() -lt 4000) { throw 'SKIP: the user is typing; try again later.' }
    [void][TsIn]::Force((Get-TsHwnd))
    Start-Sleep -Milliseconds 200
    $fg = [TsIn]::GetForegroundWindow()
    if (-not (Test-TsOwned $fg)) { throw "SKIP: foreground is '$([TsIn]::Title($fg))' (pid $([TsIn]::Pid($fg))), not the test instance." }
}

function Set-TsForeground {
    $h = Get-TsHwnd
    if ([TsIn]::IsIconic($h)) { [void][TsIn]::ShowWindow($h, 9) }
    [void][TsIn]::Force($h)
    Start-Sleep -Milliseconds 200
    Assert-TsForeground
}

function Send-Key {
    # Send-Key Tab ; Send-Key Left -Mod Alt ; Send-Key Space -Mod Ctrl,Shift ; Send-Key K -Mod Ctrl
    param([Parameter(Mandatory)] [string] $Key, [string[]] $Mod = @(), [int] $Count = 1, [int] $Delay = 60)
    $code = if ($script:VK.ContainsKey($Key)) { $script:VK[$Key] } else { [int][char]$Key.ToUpper() }
    for ($i = 0; $i -lt $Count; $i++) {
        Assert-TsForeground
        foreach ($m in $Mod) { [TsIn]::Key($script:VK[$m], $false) }
        [TsIn]::Key($code, $false); [TsIn]::Key($code, $true)
        foreach ($m in $Mod) { [TsIn]::Key($script:VK[$m], $true) }
        Start-Sleep -Milliseconds $Delay
    }
}

function Send-Keys([string] $Text) {
    Assert-TsForeground
    foreach ($c in $Text.ToCharArray()) { Assert-TsForeground; [TsIn]::Char($c); Start-Sleep -Milliseconds 15 }
    Start-Sleep -Milliseconds 200
}

function Get-TsRect {
    $r = New-Object TsIn+RECT
    [void][TsIn]::DwmGetWindowAttribute((Get-TsHwnd), 9, [ref]$r, 16)
    [pscustomobject]@{ X = $r.Left; Y = $r.Top; W = $r.Right - $r.Left; H = $r.Bottom - $r.Top }
}

# Screen coordinates, physical pixels. Refuses to click where another app's window is on top.
function Assert-TsPoint([int] $x, [int] $y) {
    $pt = New-Object TsIn+POINT; $pt.X = $x; $pt.Y = $y
    $under = [TsIn]::WindowFromPoint($pt)
    if (-not (Test-TsOwned $under)) { throw "SKIP: the window at $x,$y is '$([TsIn]::Title([TsIn]::GetAncestor($under, 2)))' (pid $([TsIn]::Pid($under))), not the test instance." }
}

function Move-TsMouse([int] $X, [int] $Y) { [TsIn]::MoveTo($X, $Y); Start-Sleep -Milliseconds 40 }

function Invoke-TsClick {
    param([int] $X, [int] $Y, [ValidateSet('Left', 'Right', 'Middle', 'X1')] [string] $Button = 'Left', [int] $Times = 1, [switch] $NoCheck)
    if (-not $NoCheck) { Assert-TsForeground }
    Move-TsMouse $X $Y
    Start-Sleep -Milliseconds 80
    if (-not $NoCheck) { Assert-TsPoint $X $Y }
    $down, $up, $data = switch ($Button) { Left { 2, 4, 0 } Right { 8, 16, 0 } Middle { 32, 64, 0 } X1 { 128, 256, 1 } }
    for ($i = 0; $i -lt $Times; $i++) { [TsIn]::Mouse($down, $data); Start-Sleep -Milliseconds 30; [TsIn]::Mouse($up, $data); Start-Sleep -Milliseconds 60 }
    Start-Sleep -Milliseconds 150
}

function Invoke-TsWheel([int] $X, [int] $Y, [int] $Delta = -120) {
    Assert-TsForeground; Move-TsMouse $X $Y; Assert-TsPoint $X $Y
    [TsIn]::Mouse(0x800, $Delta); Start-Sleep -Milliseconds 250
}

function Invoke-TsDrag {
    param([int] $X1, [int] $Y1, [int] $X2, [int] $Y2, [int] $Steps = 20, [switch] $HoldOnly, [int] $HoldMs = 100)
    Assert-TsForeground
    Move-TsMouse $X1 $Y1; Assert-TsPoint $X1 $Y1
    [TsIn]::Mouse(2, 0); Start-Sleep -Milliseconds 120
    try {
        for ($i = 1; $i -le $Steps; $i++) { Move-TsMouse ([int]($X1 + ($X2 - $X1) * $i / $Steps)) ([int]($Y1 + ($Y2 - $Y1) * $i / $Steps)) }
        Start-Sleep -Milliseconds $HoldMs
    } finally { if (-not $HoldOnly) { [TsIn]::Mouse(4, 0) } }
    Start-Sleep -Milliseconds 300
}

# A picture of the test window. By default its own pixels (PrintWindow, so nothing of the user's
# screen is in it); -Screen copies the screen inside the window's frame (Mica and flyouts included).
function Save-TsShot {
    param([Parameter(Mandatory)] [string] $Name, [switch] $Screen, [IntPtr] $Hwnd = (Get-TsHwnd))
    $r = New-Object TsIn+RECT
    if ($Screen) { [void][TsIn]::DwmGetWindowAttribute($Hwnd, 9, [ref]$r, 16) } else { [void][TsIn]::GetWindowRect($Hwnd, [ref]$r) }
    $bmp = New-Object System.Drawing.Bitmap ($r.Right - $r.Left), ($r.Bottom - $r.Top)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    if ($Screen) { Assert-TsForeground; $g.CopyFromScreen($r.Left, $r.Top, 0, 0, $bmp.Size) }
    else { $dc = $g.GetHdc(); [void][TsIn]::PrintWindow($Hwnd, $dc, 2); $g.ReleaseHdc($dc) }
    $path = Join-Path $script:TsWork "shots\$Name.png"
    New-Item -ItemType Directory -Force (Split-Path $path) | Out-Null
    $bmp.Save($path, [System.Drawing.Imaging.ImageFormat]::Png); $g.Dispose(); $bmp.Dispose()
    $path
}

# MARK: UI Automation

function Get-TsRoot([IntPtr] $Hwnd = (Get-TsHwnd)) { [System.Windows.Automation.AutomationElement]::FromHandle($Hwnd) }

function Format-TsElement($e) {
    $c = $e.Current
    $state = @()
    $pattern = $null
    if ($e.TryGetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern, [ref]$pattern)) { $state += "toggle=$($pattern.Current.ToggleState)" }
    if ($e.TryGetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern, [ref]$pattern)) { $state += "selected=$($pattern.Current.IsSelected)" }
    if ($e.TryGetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern, [ref]$pattern)) { $state += "$($pattern.Current.ExpandCollapseState)" }
    if ($e.TryGetCurrentPattern([System.Windows.Automation.RangeValuePattern]::Pattern, [ref]$pattern)) { $state += "range=$($pattern.Current.Value)" }
    if ($e.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref]$pattern) -and $c.ControlType.ProgrammaticName -match 'Edit|ComboBox') { $state += "value='$($pattern.Current.Value)'" }
    if (-not $c.IsEnabled) { $state += 'disabled' }
    if ($c.IsKeyboardFocusable) { $state += 'focusable' }
    $live = $e.GetCurrentPropertyValue([System.Windows.Automation.AutomationElement]::IsRequiredForFormProperty)
    $role = $c.ControlType.ProgrammaticName -replace '^ControlType\.', ''
    $local = if ($c.LocalizedControlType -and $c.LocalizedControlType -ne $role.ToLower()) { "($($c.LocalizedControlType))" } else { '' }
    $name = $c.Name; if ($name.Length -gt 90) { $name = $name.Substring(0, 90) + '...' }
    "$role$local '$name' $($state -join ' ')".TrimEnd()
}

# The control-view tree, indented; -Interactive lists only focusable or actionable elements.
function Get-TsTree {
    param([IntPtr] $Hwnd = (Get-TsHwnd), [switch] $Interactive, [int] $MaxDepth = 40)
    $walker = [System.Windows.Automation.TreeWalker]::ControlViewWalker
    $out = New-Object System.Collections.Generic.List[string]
    function Visit($e, $depth) {
        if ($depth -gt $MaxDepth) { return }
        $c = $e.Current
        if (-not $Interactive -or $c.IsKeyboardFocusable -or $c.ControlType.ProgrammaticName -match 'Button|Edit|ComboBox|CheckBox|Radio|Hyperlink|Slider|MenuItem|ListItem|TabItem|Spinner') {
            $out.Add((('  ' * $depth) + (Format-TsElement $e)))
        }
        $child = $walker.GetFirstChild($e)
        while ($child) { Visit $child ($depth + 1); $child = $walker.GetNextSibling($child) }
    }
    Visit (Get-TsRoot $Hwnd) 0
    $out
}

function Find-Ts {
    param([string] $Name, [string] $Type = '', [IntPtr] $Hwnd = (Get-TsHwnd), [switch] $All, [int] $Wait = 3)
    $until = (Get-Date).AddSeconds($Wait)
    do {
        $found = @((Get-TsRoot $Hwnd).FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition) |
            Where-Object { $_.Current.Name -like $Name -and (-not $Type -or $_.Current.ControlType.ProgrammaticName -eq "ControlType.$Type") })
        if ($found.Count) { if ($All) { return $found } else { return $found[0] } }
        Start-Sleep -Milliseconds 200
    } while ((Get-Date) -lt $until)
}

function Get-TsCenter($element) {
    $b = $element.Current.BoundingRectangle
    [pscustomobject]@{ X = [int]($b.X + $b.Width / 2); Y = [int]($b.Y + $b.Height / 2); Left = [int]$b.X; Top = [int]$b.Y; W = [int]$b.Width; H = [int]$b.Height }
}

# Real click on the element with this name.
function Invoke-TsOn {
    param([string] $Name, [string] $Type = '', [string] $Button = 'Left')
    $e = Find-Ts $Name $Type
    if (-not $e) { throw "No element named '$Name'." }
    $p = Get-TsCenter $e
    Invoke-TsClick $p.X $p.Y -Button $Button
}

function Get-TsFocus {
    $f = [System.Windows.Automation.AutomationElement]::FocusedElement
    if (-not $f) { return '(nothing)' }
    $p = Get-TsCenter $f
    "$(Format-TsElement $f)  @$($p.Left),$($p.Top) $($p.W)x$($p.H)"
}

# MARK: Targets for tests

# A borderless window of this run's own with a known colour (#3A7BD5) at a known place, and a line of
# large black-on-white text under it: what the screen picker tests pick and drag over.
function Start-TsColorWindow([int] $X = 40, [int] $Y = 560) {
    $code = @"
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
`$f = New-Object System.Windows.Forms.Form
`$f.FormBorderStyle = 'None'; `$f.StartPosition = 'Manual'; `$f.TopMost = `$true; `$f.ShowInTaskbar = `$false
`$f.Location = New-Object System.Drawing.Point($X, $Y); `$f.Size = New-Object System.Drawing.Size(520, 240)
`$f.BackColor = [System.Drawing.Color]::FromArgb(0x3A, 0x7B, 0xD5)
`$f.Text = 'toolshed-test-colour'
`$l = New-Object System.Windows.Forms.Label
`$l.SetBounds(20, 120, 480, 90); `$l.BackColor = 'White'; `$l.ForeColor = 'Black'; `$l.TextAlign = 'MiddleCenter'
`$l.Font = New-Object System.Drawing.Font('Segoe UI', 30); `$l.Text = 'TOOLSHED 48213'
`$f.Controls.Add(`$l)
[System.Windows.Forms.Application]::Run(`$f)
"@
    $proc = Start-Process powershell -ArgumentList '-NoProfile', '-EncodedCommand', ([Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($code))) -WindowStyle Hidden -PassThru
    $h = $null
    foreach ($i in 1..60) { Start-Sleep -Milliseconds 200; $h = [TsIn]::Windows($proc.Id) | Where-Object { [TsIn]::Title($_) -eq 'toolshed-test-colour' -and [TsIn]::IsWindowVisible($_) } | Select-Object -First 1; if ($h) { break } }
    if (-not $h) { throw 'The colour window never appeared.' }
    Add-TsWindow $h
    [pscustomobject]@{ Pid = $proc.Id; Hwnd = [long]$h; X = $X; Y = $Y }
}

# A small window of this run's own with a text box that mirrors what was typed into its title: a way
# to see whether keys reach another program (Clean keyboard should stop them).
function Start-TsTypingWindow([int] $X = 40, [int] $Y = 820) {
    $code = @"
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
`$f = New-Object System.Windows.Forms.Form
`$f.StartPosition = 'Manual'; `$f.Location = New-Object System.Drawing.Point($X, $Y); `$f.Size = New-Object System.Drawing.Size(360, 120); `$f.TopMost = `$true
`$f.Text = 'typed:'
`$t = New-Object System.Windows.Forms.TextBox; `$t.Dock = 'Top'
`$t.add_TextChanged({ `$f.Text = 'typed:' + `$t.Text })
`$f.Controls.Add(`$t)
# The hidden console's show state swallows a process's first ShowWindow.
`$f.Show(); `$f.Hide()
[System.Windows.Forms.Application]::Run(`$f)
"@
    $proc = Start-Process powershell -ArgumentList '-NoProfile', '-EncodedCommand', ([Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($code))) -WindowStyle Hidden -PassThru
    $h = $null
    foreach ($i in 1..60) { Start-Sleep -Milliseconds 200; $h = [TsIn]::Windows($proc.Id) | Where-Object { [TsIn]::Title($_) -like 'typed:*' -and [TsIn]::IsWindowVisible($_) } | Select-Object -First 1; if ($h) { break } }
    if (-not $h) { throw 'The typing window never appeared.' }
    Add-TsWindow $h
    [pscustomobject]@{ Pid = $proc.Id; Hwnd = [IntPtr]$h }
}

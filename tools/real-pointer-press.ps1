# One real pointer press, from the operating system down (#95).
#
# A Chrome DevTools `Input.dispatchMouseEvent` is injected inside the browser: it never
# crosses the window manager, so it cannot show what a hand does — the point has to be
# over *our* window on screen, at the right scale, with our window on top. This tool walks
# the whole path instead: it moves the real cursor, presses, holds, releases, and puts the
# cursor back.
#
# It only ever presses inside one window, chosen by process id, and it refuses rather than
# clicking blind:
#   * exactly one visible top-level window of that pid, with a title;
#   * that window is the foreground window after `SetForegroundWindow`;
#   * the window `WindowFromPoint` reports at the aimed point **hangs off that window** — so
#     the press cannot land on a window that happens to be sitting on top of ours.
# Every refusal exits 4 (`not measured`), the same vocabulary as `tools\probe-guard.js`: a
# machine where the press could not be made is not an app failure.
#
#   powershell -File tools\real-pointer-press.ps1 -ProcessId 1234 -CssX 210 -CssY 340 -Dpr 1
#   powershell -File ... -Clicks 2 -GapMs 80     two presses at one point: a double-click
#   powershell -File ... -MoveOnly -LeaveCursor  move the cursor there and leave it there, so the
#     page can be read while the pointer is still on it; the caller then puts it home with
#     -RestoreX/-RestoreY, using the `cursor_before` this prints.
#   powershell -File ... -ResizeClientH 300 -ResizeOnly   make the window that short (client CSS
#     px) and report what Windows actually allowed; -RestoreBounds 'x,y,w,h' puts it back. This is
#     the only resize that can be trusted under a press: a Chrome DevTools `Browser.setWindowBounds`
#     resizes the web contents *without moving the native window* (measured 2026-12-24: the page
#     reported a 420 px viewport while this tool still read the old client origin), so a press aimed
#     by the native client rect lands outside the page and the page never sees it.
#
# The page coordinates are CSS pixels; they become screen pixels through the window's own
# client origin and its DPI scale, and the page's `devicePixelRatio` is passed in so the two
# scales can be compared out loud instead of assumed equal.
param(
  [Parameter(Mandatory = $true)][int]$ProcessId,
  [int]$CssX = -1,
  [int]$CssY = -1,
  [double]$Dpr = 0,
  [int]$HoldMs = 120,
  [int]$Clicks = 1,
  [int]$GapMs = 80,
  [switch]$MoveOnly,
  [switch]$LeaveCursor,
  [int]$RestoreX = 0,
  [int]$RestoreY = 0,
  [int]$ResizeClientW = 0,
  [int]$ResizeClientH = 0,
  [string]$RestoreBounds = '',
  [switch]$ResizeOnly
)
$ErrorActionPreference = 'Stop'

Add-Type @"
using System;
using System.Text;
using System.Runtime.InteropServices;
public class RealPress {
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr l);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowTextW(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h, ref POINT p);
  [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(POINT p);
  [DllImport("user32.dll")] public static extern IntPtr GetAncestor(IntPtr h, uint flags);
  [DllImport("user32.dll")] public static extern IntPtr SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr h, int x, int y, int w, int hh, bool repaint);
  [DllImport("user32.dll")] public static extern bool GetCursorPos(out POINT p);
  [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern uint SendInput(uint n, INPUT[] inputs, int cbSize);
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  public struct RECT { public int left, top, right, bottom; }
  public struct POINT { public int x, y; }
  public struct MOUSEINPUT { public int dx; public int dy; public uint mouseData; public uint dwFlags; public uint time; public IntPtr dwExtraInfo; }
  public struct INPUT { public uint type; public MOUSEINPUT mi; }
  public const uint INPUT_MOUSE = 0;
  public const uint MOUSEEVENTF_LEFTDOWN = 0x0002;
  public const uint MOUSEEVENTF_LEFTUP = 0x0004;
}
"@

function Refuse([string]$why) {
  Write-Output "state=not-measured"
  Write-Output "refusal=$why"
  exit 4
}

# A press needs a point; a resize does not.
if (-not $ResizeOnly -and ($CssX -lt 0 -or $CssY -lt 0)) {
  Refuse "no point to press: pass -CssX and -CssY, or ask for -ResizeOnly"
}

# A DPI-unaware caller gets virtualised coordinates: SetCursorPos would move to a
# scaled-down point and the press would land somewhere else on screen.
$aware = [RealPress]::SetProcessDPIAware()
Write-Output "set_dpi_aware=$aware"

# The one window of that pid we may press inside.
$found = New-Object System.Collections.ArrayList
$cb = [RealPress+EnumProc] {
  param($h, $l)
  $own = 0
  [void][RealPress]::GetWindowThreadProcessId($h, [ref]$own)
  if ([int]$own -eq $ProcessId -and [RealPress]::IsWindowVisible($h)) {
    $sb = New-Object System.Text.StringBuilder 256
    $n = [RealPress]::GetWindowTextW($h, $sb, 256)
    $r = New-Object RealPress+RECT
    [void][RealPress]::GetWindowRect($h, [ref]$r)
    if ($n -gt 0 -and ($r.right - $r.left) -gt 100) {
      [void]$found.Add(@{ h = $h; title = $sb.ToString(0, $n); w = ($r.right - $r.left); hh = ($r.bottom - $r.top) })
    }
  }
  return $true
}
[void][RealPress]::EnumWindows($cb, [IntPtr]::Zero)
if ($found.Count -ne 1) {
  Refuse "pid $ProcessId has $($found.Count) visible titled windows, expected exactly 1"
}
$hwnd = $found[0].h
Write-Output ("window=pid {0} {1}x{2} '{3}'" -f $ProcessId, $found[0].w, $found[0].hh, $found[0].title)

# On top, or the press goes to whatever window the operator left above ours.
$setFg = [RealPress]::SetForegroundWindow($hwnd)
Start-Sleep -Milliseconds 120
$fg = [RealPress]::GetForegroundWindow()
Write-Output "foreground_ours=$($fg -eq $hwnd) set_foreground=$setFg"
if ($fg -ne $hwnd) { Refuse "the window is not the foreground window after SetForegroundWindow" }

# Screen geometry first: the resize and the press both go through the window's own scale.
$dpi = [RealPress]::GetDpiForWindow($hwnd)
$scale = $dpi / 96.0
Write-Output "window_dpi=$dpi scale=$scale page_dpr=$Dpr"
if ($Dpr -gt 0 -and [Math]::Abs($scale - $Dpr) -gt 0.01) {
  Refuse "the page reports devicePixelRatio=$Dpr while the window's DPI scale is $scale, so CSS pixels do not map to screen pixels one way"
}

# The window's size, when the caller asks for a different one. This is the only resize a press
# under it can trust: it goes through the window manager, so the native window, its client area and
# the page inside all move together. Windows is free to refuse (the app may set a minimum), so what
# it allowed is printed rather than what was asked for.
function WindowRectOf([IntPtr]$h) {
  $r = New-Object RealPress+RECT
  [void][RealPress]::GetWindowRect($h, [ref]$r)
  return $r
}
function ClientRectOf([IntPtr]$h) {
  $r = New-Object RealPress+RECT
  [void][RealPress]::GetClientRect($h, [ref]$r)
  return $r
}

if ($RestoreBounds -ne '') {
  $p = $RestoreBounds.Split(',')
  if ($p.Count -ne 4) { Refuse "RestoreBounds '$RestoreBounds' is not x,y,w,h" }
  $okMove = [RealPress]::MoveWindow($hwnd, [int]$p[0], [int]$p[1], [int]$p[2], [int]$p[3], $true)
  Start-Sleep -Milliseconds 500
  $rb = WindowRectOf $hwnd
  $got = '{0},{1},{2},{3}' -f $rb.left, $rb.top, ($rb.right - $rb.left), ($rb.bottom - $rb.top)
  Write-Output "restore_moved=$okMove restored=$got wanted=$RestoreBounds"
  if (-not $okMove -or $got -ne $RestoreBounds) { Write-Output 'state=failed'; exit 1 }
  if ($ResizeOnly) { Write-Output 'presses=0 resize_only=true'; Write-Output 'state=measured'; exit 0 }
}

if ($ResizeClientW -gt 0 -or $ResizeClientH -gt 0) {
  $o0 = WindowRectOf $hwnd
  $c0 = ClientRectOf $hwnd
  $frameW = ($o0.right - $o0.left) - $c0.right
  $frameH = ($o0.bottom - $o0.top) - $c0.bottom
  $wantW = if ($ResizeClientW -gt 0) { [int][Math]::Round($ResizeClientW * $scale) } else { $c0.right }
  $wantH = if ($ResizeClientH -gt 0) { [int][Math]::Round($ResizeClientH * $scale) } else { $c0.bottom }
  $okMove = [RealPress]::MoveWindow($hwnd, $o0.left, $o0.top, $frameW + $wantW, $frameH + $wantH, $true)
  Start-Sleep -Milliseconds 700
  $o1 = WindowRectOf $hwnd
  $c1 = ClientRectOf $hwnd
  Write-Output ("window_before={0},{1},{2},{3}" -f $o0.left, $o0.top, ($o0.right - $o0.left), ($o0.bottom - $o0.top))
  Write-Output ("resize_asked_css={0}x{1} frame_px={2}x{3} moved={4}" -f $ResizeClientW, $ResizeClientH, $frameW, $frameH, $okMove)
  Write-Output ("resize_outer_px={0}x{1} client_px={2}x{3} client_css={4}x{5}" -f ($o1.right - $o1.left), ($o1.bottom - $o1.top), $c1.right, $c1.bottom, [int][Math]::Round($c1.right / $scale), [int][Math]::Round($c1.bottom / $scale))
  if (-not $okMove) { Write-Output 'state=failed'; exit 1 }
  if ($ResizeOnly) { Write-Output 'presses=0 resize_only=true'; Write-Output 'state=measured'; exit 0 }
}

# Screen point: this window's own client origin, scaled by the DPI Windows reports for it.
$origin = New-Object RealPress+POINT
[void][RealPress]::ClientToScreen($hwnd, [ref]$origin)
$x = [int][Math]::Round($origin.x + $CssX * $scale)
$y = [int][Math]::Round($origin.y + $CssY * $scale)
Write-Output "client_origin=$($origin.x),$($origin.y) aimed=$($x),$($y) css=$($CssX),$($CssY)"

# Who is actually at that point? A window that is not ours means the press would be spent
# somewhere else, and that is a refusal, not a measurement of the app. The node at a point
# inside a WebView2 page is the WebView2 **child** window, and that window's pid is the browser
# process, not the app's (measured: pid 10796 for an app at pid 14232), so the test is whether
# the hit window hangs off our own window — `GetAncestor(GA_ROOT)` — rather than whether the
# pid matches. A same-pid test would refuse every WebView2 press.
$pt = New-Object RealPress+POINT
$pt.x = $x; $pt.y = $y
$hit = [RealPress]::WindowFromPoint($pt)
$hitPid = 0
[void][RealPress]::GetWindowThreadProcessId($hit, [ref]$hitPid)
$root = [RealPress]::GetAncestor($hit, 2)   # GA_ROOT
Write-Output "window_from_point=$hit pid=$hitPid root_equals_target=$($root -eq $hwnd)"
if ($root -ne $hwnd) {
  Refuse "the window at the aimed point (hwnd $hit, pid $hitPid) does not hang off window $hwnd, so the press would be spent somewhere else"
}

$before = New-Object RealPress+POINT
[void][RealPress]::GetCursorPos([ref]$before)
if (-not [RealPress]::SetCursorPos($x, $y)) { Refuse "SetCursorPos failed" }
$landed = New-Object RealPress+POINT
[void][RealPress]::GetCursorPos([ref]$landed)
Write-Output "cursor_before=$($before.x),$($before.y) cursor_after_move=$($landed.x),$($landed.y)"
if ($landed.x -ne $x -or $landed.y -ne $y) { Refuse "the cursor is at $($landed.x),$($landed.y) after being moved to $x,$y" }
# One INPUT is 40 bytes on x64 (the union's alignment pads the type field); asking the
# struct itself keeps that number honest on any pointer size.
$INPUT_SIZE = [System.Runtime.InteropServices.Marshal]::SizeOf((New-Object RealPress+INPUT))
Write-Output "input_struct_bytes=$INPUT_SIZE"

function Press([uint32]$flag) {
  # The nested MOUSEINPUT is a value type: setting a field through `$inp.mi.dwFlags` writes to
  # a copy, so the whole struct is built first and assigned once.
  $mi = New-Object RealPress+MOUSEINPUT
  $mi.dwFlags = $flag
  $inp = New-Object RealPress+INPUT
  $inp.type = [RealPress]::INPUT_MOUSE
  $inp.mi = $mi
  return [RealPress]::SendInput(1, @($inp), $script:INPUT_SIZE)
}

$state = 'measured'
if ($MoveOnly) {
  Write-Output "presses=0 move_only=true"
} else {
  # More than one press at the same point, inside the double-click time, is what a real
  # double-click is: the second press lands wherever the first one left the page.
  for ($i = 1; $i -le $Clicks; $i += 1) {
    $down = Press ([RealPress]::MOUSEEVENTF_LEFTDOWN)
    Start-Sleep -Milliseconds $HoldMs
    $up = Press ([RealPress]::MOUSEEVENTF_LEFTUP)
    Write-Output "press=$i down_inputs=$down up_inputs=$up hold_ms=$HoldMs"
    if ($down -ne 1 -or $up -ne 1) { $state = 'failed' }
    if ($i -lt $Clicks) { Start-Sleep -Milliseconds $GapMs }
  }
  Write-Output "presses=$Clicks gap_ms=$GapMs"
}

if ($LeaveCursor) {
  # The caller is reading the page **while the pointer is still on it**: putting the cursor back
  # would move it off the row the caller is asking about. The caller owns the cursor from here and
  # is expected to call again with -RestoreX/-RestoreY, which it takes from `cursor_before` here.
  Write-Output "cursor_left_at=$($landed.x),$($landed.y)"
} else {
  $pin = ($RestoreX -ne 0 -or $RestoreY -ne 0)
  $rx = if ($pin) { $RestoreX } else { $before.x }
  $ry = if ($pin) { $RestoreY } else { $before.y }
  [void][RealPress]::SetCursorPos($rx, $ry)
  $restored = New-Object RealPress+POINT
  [void][RealPress]::GetCursorPos([ref]$restored)
  Write-Output "cursor_restored=$($restored.x),$($restored.y) wanted=$($rx),$($ry)"
  if ($restored.x -ne $rx -or $restored.y -ne $ry) { $state = 'failed' }
}
Write-Output "state=$state"
if ($state -ne 'measured') { exit 1 }
exit 0

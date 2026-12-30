# #41 live check: what actually happens when you close GoonFlow, and when the
# panic key hides it. Run against a *copy* of the release exe in a scratch
# folder so no real vault is ever attached (no flow.cfg beside it).
#
#   Q1 close the window (X / Alt+F4) -> does the process exit?
#   Q2 panic-tap hides it           -> is the process still alive, and is the
#                                      window reachable again without the hotkey?
#   Q3 launch a second copy while a hidden one runs -> one instance or two?
#
# Ctrl+Alt+L is the *tap* path only. Never hold it: holding is the erase path.
#
# #80 added the verdict. This script used to print what it saw and exit 0 whatever
# happened - "single instance NOT working" was a line a caller could read, but the
# exit code said success, so verify-artifact's step 2 could not fail. Now each of the
# three questions gets a verdict and the exit code carries it: 0 passed, 1 failed,
# 4 not measured (a question that could not be asked proves nothing either way).
# It also refuses to run while an instance it did not start is up: the run ends by
# stopping every GoonFlow process it can find, and doing that to a session someone
# else is using is not a measurement.
#
# #113 added the landing rule in front of Q2 (tools\panic-key-landing.ps1): no
# `panic hotkey event` line in the instance's stderr means the injected key never arrived,
# and then Q2 was never asked - and neither was Q3, whose question is about a window that
# had been hidden. Both report `not measured` instead of a verdict.
param(
  [string]$Src = 'C:\Source\TheGoonFlow\target\release\GoonFlow.exe'
)
$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot 'panic-key-landing.ps1')
$foreign = @(Get-Process GoonFlow -ErrorAction SilentlyContinue)
if ($foreign.Count) {
  Write-Output "NOT MEASURED: GoonFlow already running (pid $($foreign.Id -join ', ')) - this test stops every GoonFlow process it finds at the end, so it will not run next to someone else's session. Close that instance first."
  exit 4
}
if (-not (Test-Path $Src)) { Write-Output "FAIL: no exe at $Src"; exit 1 }
Add-Type @"
using System;
using System.Text;
using System.Runtime.InteropServices;
using System.Collections.Generic;
public class Win2 {
  [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, IntPtr extra);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr lParam);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowTextW(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassNameW(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern IntPtr SendMessageW(IntPtr h, uint msg, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern int GetWindowLongW(IntPtr h, int idx);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  public struct RECT { public int Left, Top, Right, Bottom; }
  public const uint UP = 2, WM_CLOSE = 0x10;
  public const int GWL_EXSTYLE = -20;
  public const int WS_EX_TOOLWINDOW = 0x00000080, WS_EX_TRANSPARENT = 0x00000020, WS_EX_LAYERED = 0x00080000;

  // What "a window the user can see" means, and why it needs a rule at all.
  // Measured 2026-12-14 on the release build: a Tauri app that uses the single
  // instance plugin always keeps one plumbing window alive - title
  // `dev.goonflow.desktop-siw`, class `dev.goonflow.desktop-sic`, 16x16 at (0,0),
  // WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT | WS_EX_LAYERED - and it keeps WS_VISIBLE
  // when the panic hotkey hides the app. The app window itself does hide (`Flow`
  // visible=True, then False, then True again), so a check that called that helper
  // "a visible titled window" could never pass on any build of this app. It was
  // measuring plumbing, not what a person can see. The helper also paints nothing:
  // the 16x16 patch of screen it covers is byte-identical with the app hidden and
  // with the app closed (all 256 pixels FF000000).
  //
  // So a window only counts when it is visible, has a non-zero rectangle, and is not
  // a tool window. A tool window cannot appear in the taskbar or the alt-tab list.
  // Every excluded window is still printed, with the reason, so nothing disappears
  // from the report silently.
  public static bool Presentable(IntPtr h) {
    if (!IsWindowVisible(h)) return false;
    if ((GetWindowLongW(h, GWL_EXSTYLE) & WS_EX_TOOLWINDOW) != 0) return false;
    RECT r;
    if (!GetWindowRect(h, out r)) return false;
    return (r.Right - r.Left) > 0 && (r.Bottom - r.Top) > 0;
  }
  static string WhySkipped(IntPtr h) {
    int ex = GetWindowLongW(h, GWL_EXSTYLE);
    RECT r; GetWindowRect(h, out r);
    var p = new List<string>();
    if ((ex & WS_EX_TOOLWINDOW) != 0) p.Add("tool window: not in the taskbar or alt-tab");
    if ((ex & WS_EX_TRANSPARENT) != 0) p.Add("click-through");
    if ((ex & WS_EX_LAYERED) != 0) p.Add("layered");
    p.Add((r.Right - r.Left) + "x" + (r.Bottom - r.Top) + " at (" + r.Left + "," + r.Top + ")");
    return string.Join(", ", p.ToArray());
  }
  public static void TapPanic() {
    keybd_event(0x11, 0, 0, IntPtr.Zero); keybd_event(0x12, 0, 0, IntPtr.Zero);
    keybd_event(0x4C, 0, 0, IntPtr.Zero);
    keybd_event(0x4C, 0, UP, IntPtr.Zero); keybd_event(0x12, 0, UP, IntPtr.Zero); keybd_event(0x11, 0, UP, IntPtr.Zero);
  }
  public static List<IntPtr> Titled(uint target) {
    var list = new List<IntPtr>();
    EnumWindows((h, l) => {
      uint pid; GetWindowThreadProcessId(h, out pid);
      if (pid == target) {
        var sb = new StringBuilder(256);
        if (GetWindowTextW(h, sb, 256) > 0) list.Add(h);
      }
      return true;
    }, IntPtr.Zero);
    return list;
  }
  public static List<IntPtr> PresentableTitled(uint target) {
    var list = new List<IntPtr>();
    EnumWindows((h, l) => {
      uint pid; GetWindowThreadProcessId(h, out pid);
      if (pid == target && Presentable(h)) {
        var sb = new StringBuilder(256);
        if (GetWindowTextW(h, sb, 256) > 0) list.Add(h);
      }
      return true;
    }, IntPtr.Zero);
    return list;
  }
  public static string Describe(uint target) {
    var parts = new List<string>();
    EnumWindows((h, l) => {
      uint pid; GetWindowThreadProcessId(h, out pid);
      if (pid == target) {
        var sb = new StringBuilder(256);
        int n = GetWindowTextW(h, sb, 256);
        if (n > 0) {
          if (IsWindowVisible(h) && !Presentable(h))
            parts.Add("SKIP " + sb.ToString(0, n) + " [" + WhySkipped(h) + "]");
          else
            parts.Add((IsWindowVisible(h) ? "VIS " : "HID ") + sb.ToString(0, n));
        }
      }
      return true;
    }, IntPtr.Zero);
    return string.Join(" | ", parts);
  }
}
"@

$src = "C:\Source\TheGoonFlow\target\release\GoonFlow.exe"
$sandbox = Join-Path $env:TEMP "goon-exit-test"
Remove-Item $sandbox -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Path $sandbox -Force | Out-Null
$exe = Join-Path $sandbox "GoonFlow.exe"
Copy-Item $src $exe
"exe copy: $exe  (no flow.cfg here -> no vault is attached)"
""

function Alive($proc) {
  $p = Get-Process -Id $proc.Id -ErrorAction SilentlyContinue
  if (-not $p) { return $null }
  return $p
}

function StartOne() {
  $p = Start-Process $exe -RedirectStandardError "$sandbox\stderr.log" -PassThru
  Start-Sleep -Seconds 5
  return $p
}

# Each question gets one of three states, printed with the observation that earned it:
# pass, fail, or not measured. "not measured" is not a soft pass - it means the
# question could not be asked, and verify-artifact counts it separately.
$verdicts = [ordered]@{ Q1 = 'not measured'; Q2 = 'not measured'; Q3 = 'not measured' }

# ---- Q1: does closing the window exit the process? --------------------------
$p = StartOne
"Q1  launched pid $($p.Id)"
"    windows      : $([Win2]::Describe($p.Id))"
$wins = [Win2]::Titled($p.Id)
$app = [Win2]::PresentableTitled($p.Id)
if ($wins.Count -eq 0) { "    NO titled window - test inconclusive"; Stop-Process -Id $p.Id -Force }
elseif ($app.Count -eq 0) {
  "    NOT MEASURED: no presentable titled window to close - every titled window of this process is plumbing"
  Stop-Process -Id $p.Id -Force
}
else {
  # close the window the user can see, never a plumbing window: WM_CLOSE to the
  # single-instance helper would not exit the app and Q1 would read as a false fail
  [void][Win2]::SendMessageW($app[0], [Win2]::WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero)
  "    WM_CLOSE sent to hwnd $($app[0]) (presentable titled windows: $($app.Count) of $($wins.Count) titled)"
  Start-Sleep -Seconds 4
  $alive = Get-Process -Id $p.Id -ErrorAction SilentlyContinue
  "Q1  after close  : process $(if ($alive) { 'STILL RUNNING (pid ' + $p.Id + ')' } else { 'gone' })"
  $verdicts['Q1'] = if ($alive) { 'fail' } else { 'pass' }
  if ($alive) { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue }
}
Start-Sleep -Seconds 2

# ---- Q2/Q3: hidden by panic tap, then a second launch ----------------------
$p = StartOne
"Q2  launched pid $($p.Id)"
"    before tap   : $([Win2]::Describe($p.Id))"
[Win2]::TapPanic()
Start-Sleep -Milliseconds 2500
$afterTap = [Win2]::Describe($p.Id)
"    after tap    : $afterTap"
$alive = Get-Process -Id $p.Id -ErrorAction SilentlyContinue
"Q2  after hide   : process $(if ($alive) { 'STILL RUNNING (pid ' + $p.Id + ')' } else { 'gone' })"
# hiding counts only if the process is alive AND no window the user could see is left
# visible; a window that stayed visible while the process survived is a fail, not a
# pass. The rule behind "could see" is Presentable() above - it is what made this
# check able to pass at all, and the excluded windows are named in the line above.
#
# #113 sits in front of that verdict: the tap is *injected*, so the run must first show the
# keystroke reached this instance. The app logs `panic hotkey event:` for every real hotkey,
# and no line means the key never arrived - a window that stayed visible then says nothing
# about hiding, which is exactly the FAIL this script printed twice on a locked session.
$landed = Get-PanicKeyLanded -Log "$sandbox\stderr.log"
"    hotkey       : $(Format-PanicKeyLanding $landed)"
"    seen now     : $(Get-LockScreenObservation)"
$hidden = ($alive -and ($afterTap -notmatch 'VIS '))
if ($null -eq $landed) {
  $verdicts['Q2'] = 'not measured'
  "Q2  verdict      : not measured - no stderr log was written, so nothing shows the keystroke reached the app"
} elseif (-not $landed) {
  $verdicts['Q2'] = 'not measured'
  "Q2  verdict      : not measured - the keystroke never reached the app, so hiding was never asked. It says nothing about the app, and until #113 this line read 'fail'"
} else {
  $verdicts['Q2'] = if (-not $alive) { 'fail' } elseif ($hidden) { 'pass' } else { 'fail' }
  "Q2  verdict      : $(if ($verdicts.Q2 -eq 'pass') { 'pass - panic tap hid the window and the process survived' } else { 'fail - expected: process alive with no visible titled window' })"
}

# Q3 (the #41 fix): the second launch must hand off to the running instance —
# the hidden window comes back and only ONE process is left alive.
$q = StartOne
Start-Sleep -Seconds 3
$afterHandoff = [Win2]::Describe($p.Id)
"Q3  second launch: pid $($q.Id); after handoff the window is $afterHandoff"
$still = Get-Process -Id $p.Id -ErrorAction SilentlyContinue
$second = Get-Process -Id $q.Id -ErrorAction SilentlyContinue
$all = @(Get-Process GoonFlow -ErrorAction SilentlyContinue)
"Q3  first  instance (hidden one): $(if ($still) { 'alive, pid ' + $p.Id } else { 'gone' })"
"Q3  second instance             : $(if ($second) { 'STILL RUNNING (pid ' + $q.Id + ') - single instance NOT working' } else { 'exited after handing off' })"
"Q3  live GoonFlow processes     : $($all.Count) (pids $($all.Id -join ', '))"
$q3ok = ($still -and (-not $second) -and $all.Count -eq 1 -and ($afterHandoff -match 'VIS '))
if ($verdicts['Q2'] -ne 'pass') {
  # #113: Q3's question is "the *hidden* window comes back". If the tap never hid the
  # instance, a visible window afterwards proves nothing, and charging it as a pass is the
  # false green this card is about - a locked session printed "Q3=pass" while nothing was
  # revealed. The hand-off halves that were observed are printed above as observations.
  $verdicts['Q3'] = 'not measured'
  "Q3  verdict      : not measured - the instance was not hidden by the tap, so 'the hidden window comes back' was not asked"
} else {
  $verdicts['Q3'] = if ($q3ok) { 'pass' } else { 'fail' }
  "Q3  verdict      : $(if ($q3ok) { 'pass - one process left, its window visible again' } else { 'fail - expected: first instance alive and visible, second gone, exactly one process' })"
}

"--- stderr of the last instance ---"
Get-Content "$sandbox\stderr.log" -ErrorAction SilentlyContinue | Select-Object -First 12
Get-Process GoonFlow -ErrorAction SilentlyContinue | ForEach-Object { Stop-Process -Id $_.Id -Force -ErrorAction SilentlyContinue }
""
$passed = @($verdicts.GetEnumerator() | Where-Object { $_.Value -eq 'pass' }).Count
$failed = @($verdicts.GetEnumerator() | Where-Object { $_.Value -eq 'fail' }).Count
$unmeasured = @($verdicts.GetEnumerator() | Where-Object { $_.Value -ne 'pass' -and $_.Value -ne 'fail' }).Count
$perQuestion = ($verdicts.GetEnumerator() | ForEach-Object { $_.Key + '=' + $_.Value }) -join ' '
"close-exit summary: $perQuestion"
"close-exit checks: $passed passed, $failed failed, $unmeasured not measured"
if ($failed) { exit 1 }
if ($unmeasured) { exit 4 }
"done (everything stopped, all three questions passed)"
exit 0

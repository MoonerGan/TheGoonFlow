# #23 smoke v2: correct visibility probe (titled windows only, so the
# global-hotkey message window can't confuse MainWindowHandle).
# Tap Ctrl+Alt+L only - NEVER hold, that is the crypto-erase path.
#
# Two changes, both from #80 (the "a check that reports success while it measured
# nothing" family):
#
#   * it had no verdict at all. It printed three lines of window titles and exited 0
#     whether the tap hid the window or not, so verify-artifact's step 3 could only
#     ever be as sharp as whoever was reading the output. The three states now have a
#     verdict and an exit code: 0 passed, 1 failed, 4 not measured (no titled window
#     to look at, so nothing was proven either way).
#   * it launched `target\release\GoonFlow.exe` by hardcoded path even when the caller
#     had copied the artifact elsewhere, and it tapped the **global** panic hotkey -
#     which hides whichever GoonFlow window is focused, not just the one this script
#     started. So: -Exe says which artifact is under test, and the script refuses to
#     run while an instance it did not start is already up. Tapping the panic key in
#     someone else's session is not a measurement, it is vandalism.
#   * #113 added the landing rule, shared through tools\panic-key-landing.ps1: if the app
#     logged no `panic hotkey event` line, the key never arrived and the answer about
#     hiding is `not measured` (exit 4), not FAIL.
#   * #115 added the vault guard the sibling panic checks already had: a flow.cfg or
#     goonflow-vault beside -Exe means the tap would end a real vault session (lock_core,
#     and do_scrub when flagged), so the script aborts before it starts anything.
param(
  [string]$Exe = 'C:\Source\TheGoonFlow\target\release\GoonFlow.exe'
)
$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot 'panic-key-landing.ps1')
if (-not (Test-Path $Exe)) { Write-Output "FAIL: no exe at $Exe"; exit 1 }
# #115: a vault beside the target means this tap ends a **real** vault session, so the check
# refuses, in the same shape as panic-hold-test.ps1 and panic-stale-test.ps1. The tap handler
# is not cosmetic: lib.rs:1498-1509 prints "panic tap: locking + hiding" and calls
# lock_core - "lock_core ends the vault session, and that is what closes the extra windows" -
# then do_scrub when the scrub-on-lock flag is on. Hiding the window is the half a person
# sees; ending the vault session is the half that matters.
$vdir = Split-Path $Exe -Parent
if ((Test-Path (Join-Path $vdir 'flow.cfg')) -or (Test-Path (Join-Path $vdir 'goonflow-vault'))) {
  Write-Output "ABORT: a vault is attached beside $Exe. Copy the exe somewhere without flow.cfg and pass that with -Exe."
  exit 1
}
$foreign = @(Get-Process GoonFlow -ErrorAction SilentlyContinue)
if ($foreign.Count) {
  Write-Output "NOT MEASURED: GoonFlow already running (pid $($foreign.Id -join ', ')) - this test taps the global panic key and would hide a window it did not open. Close that instance first."
  exit 4
}
Add-Type @"
using System;
using System.Text;
using System.Runtime.InteropServices;
using System.Collections.Generic;
public class Win {
  [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, IntPtr extra);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr lParam);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowTextW(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern int GetWindowLongW(IntPtr h, int idx);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  public struct RECT { public int Left, Top, Right, Bottom; }
  public const uint UP = 2;
  public const int GWL_EXSTYLE = -20;
  public const int WS_EX_TOOLWINDOW = 0x00000080, WS_EX_TRANSPARENT = 0x00000020, WS_EX_LAYERED = 0x00080000;
  public static void Tap() {
    keybd_event(0x11, 0, 0, IntPtr.Zero); keybd_event(0x12, 0, 0, IntPtr.Zero);
    keybd_event(0x4C, 0, 0, IntPtr.Zero);
    keybd_event(0x4C, 0, UP, IntPtr.Zero); keybd_event(0x12, 0, UP, IntPtr.Zero); keybd_event(0x11, 0, UP, IntPtr.Zero);
  }

  // "Visible" here means "something a person could see": visible, a non-zero
  // rectangle, and not a tool window. The measured reason this is needed is in
  // tools\close-exit-test.ps1 - the single-instance plumbing window
  // (`dev.goonflow.desktop-siw`, class `dev.goonflow.desktop-sic`, 16x16 at (0,0),
  // tool window + click-through + layered) keeps WS_VISIBLE while the app is hidden
  // and paints nothing, so counting it made this test impossible to pass. Excluded
  // windows are printed with their reason rather than dropped.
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
    if ((ex & WS_EX_TOOLWINDOW) != 0) p.Add("tool window");
    if ((ex & WS_EX_TRANSPARENT) != 0) p.Add("click-through");
    if ((ex & WS_EX_LAYERED) != 0) p.Add("layered");
    p.Add((r.Right - r.Left) + "x" + (r.Bottom - r.Top) + " at (" + r.Left + "," + r.Top + ")");
    return string.Join(", ", p.ToArray());
  }
  public static List<string> TitledWindows(uint target) {
    var list = new List<string>();
    EnumWindows((h, l) => {
      uint pid; GetWindowThreadProcessId(h, out pid);
      if (pid == target) {
        var sb = new StringBuilder(256);
        int n = GetWindowTextW(h, sb, 256);
        if (n > 0) {
          if (IsWindowVisible(h) && !Presentable(h))
            list.Add("SKIP " + sb.ToString(0, n) + " [" + WhySkipped(h) + "]");
          else
            list.Add((IsWindowVisible(h) ? "VIS " : "HID ") + sb.ToString(0, n));
        }
      }
      return true;
    }, IntPtr.Zero);
    return list;
  }
}
"@

function Visible([int]$procId) {
  # titled windows of this process that a person could actually see: Presentable()
  # above. ($procId, not $pid: $PID is an automatic read-only variable in PowerShell.)
  @([Win]::TitledWindows($procId) | Where-Object { $_.StartsWith('VIS ') }).Count
}

$p = Start-Process $Exe -RedirectStandardError "$env:TEMP\goon-stderr.log" -PassThru
$fail = 0
try {
  Start-Sleep -Seconds 5
  $before = [Win]::TitledWindows($p.Id) -join ' | '
  "exe         : $Exe"
  "before      : $before"
  if (@([Win]::TitledWindows($p.Id)).Count -eq 0) {
    "NOT MEASURED: no titled window for pid $($p.Id) - the visibility states cannot be judged"
    exit 4
  }
  if ((Visible $p.Id) -eq 0) {
    "FAIL: the window is not visible before any tap, so 'tap hides it' proves nothing"
    exit 1
  }
  [Win]::Tap()
  Start-Sleep -Milliseconds 2500
  $after1 = [Win]::TitledWindows($p.Id) -join ' | '
  "after tap   : $after1"
  $hidden = (Visible $p.Id) -eq 0
  if (-not $hidden) { $fail = 1 }
  [Win]::Tap()
  Start-Sleep -Milliseconds 1500
  $after2 = [Win]::TitledWindows($p.Id) -join ' | '
  "after tap2  : $after2"
  $back = (Visible $p.Id) -gt 0
  # #113: the app is the witness that the keystroke arrived - its hotkey handler logs
  # `panic hotkey event:` for every real event. Until this guard existed, a session where
  # the injected key was never delivered printed "PANIC TAP FAIL: tap hides = False", a
  # verdict about the app drawn from a run that measured only the input path. No landing,
  # no verdict: the state is `not measured`, exit 4.
  $landed = Get-PanicKeyLanded -Log "$env:TEMP\goon-stderr.log"
  "hotkey      : $(Format-PanicKeyLanding $landed)"
  "seen now    : $(Get-LockScreenObservation)"
  if ($null -eq $landed) {
    "NOT MEASURED: no stderr log was written, so nothing shows whether the keystroke reached the app"
    exit 4
  }
  if (-not $landed) {
    "NOT MEASURED: the keystroke never reached the app, so the hide path was never asked - this is not a statement about the app"
    exit 4
  }
  $fail = 0
  if (-not $hidden) { $fail = 1 }
  if (-not $back) { $fail = 1 }
  if ($fail) {
    "PANIC TAP FAIL: the key landed and tap hides = $([bool]$hidden), second tap shows = $([bool]$back)"
    exit 1
  }
  "PANIC TAP OK (tap hides the window, second tap shows it again)"
  exit 0
} finally {
  Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
  "--- stderr ---"
  Get-Content "$env:TEMP\goon-stderr.log" -ErrorAction SilentlyContinue
}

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
param(
  [string]$Exe = 'C:\Source\TheGoonFlow\target\release\GoonFlow.exe'
)
$ErrorActionPreference = "Stop"
if (-not (Test-Path $Exe)) { Write-Output "FAIL: no exe at $Exe"; exit 1 }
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
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  public const uint UP = 2;
  public static void Tap() {
    keybd_event(0x11, 0, 0, IntPtr.Zero); keybd_event(0x12, 0, 0, IntPtr.Zero);
    keybd_event(0x4C, 0, 0, IntPtr.Zero);
    keybd_event(0x4C, 0, UP, IntPtr.Zero); keybd_event(0x12, 0, UP, IntPtr.Zero); keybd_event(0x11, 0, UP, IntPtr.Zero);
  }
  public static List<string> TitledWindows(uint target) {
    var list = new List<string>();
    EnumWindows((h, l) => {
      uint pid; GetWindowThreadProcessId(h, out pid);
      if (pid == target) {
        var sb = new StringBuilder(256);
        int n = GetWindowTextW(h, sb, 256);
        if (n > 0) list.Add((IsWindowVisible(h) ? "VIS " : "HID ") + sb.ToString(0, n));
      }
      return true;
    }, IntPtr.Zero);
    return list;
  }
}
"@

function Visible([int]$procId) {
  # titled windows of this process that are actually visible. ($procId, not $pid:
  # $PID is an automatic read-only variable in PowerShell.)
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
  if (-not $back) { $fail = 1 }
  if ($fail) {
    "PANIC TAP FAIL: tap hides = $([bool]$hidden), second tap shows = $([bool]$back)"
    exit 1
  }
  "PANIC TAP OK (tap hides the window, second tap shows it again)"
  exit 0
} finally {
  Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
  "--- stderr ---"
  Get-Content "$env:TEMP\goon-stderr.log" -ErrorAction SilentlyContinue
}

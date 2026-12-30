# One landing check, shared by every panic-key check (#113).
#
# Each panic-key check injects Ctrl+Alt+L with keybd_event and then decides something about
# the app from what it sees: a window that is or is not visible, a `crypto-erasing` line that
# is or is not in stderr. None of them could tell "the app did not hide" from "the keystroke
# never arrived". On a locked session the injected key is not delivered, the window stays
# visible, and `panic-tap-test.ps1` / `close-exit-test.ps1` printed FAIL about the app while
# measuring only the input path - while `panic-stale-test.ps1` printed PASS, because "no
# crypto-erasing line" is exactly what a keystroke that never landed also looks like.
#
# The app is the witness, and it already speaks: its hotkey handler writes
# `panic hotkey event:` to stderr for every real event, tap or hold. A verdict about the app
# therefore requires that line. Without it the only honest state is `not measured` (exit 4),
# which is neither a pass nor a statement about the app's behaviour.
#
# Callers: panic-tap-test.ps1, close-exit-test.ps1, panic-hold-test.ps1, panic-stale-test.ps1.
# Kept in one file because four copies of this rule is what #70 is about.

function Get-PanicKeyLanded {
  # $true  - the app logged a hotkey event, so the keystroke reached it
  # $false - a log exists and logged none, so the keystroke did not reach it
  # $null  - no log to read, so nothing was observed
  param([string]$Log)
  if (-not $Log -or -not (Test-Path $Log)) { return $null }
  $hit = @(Get-Content $Log -ErrorAction SilentlyContinue |
    Select-String -SimpleMatch 'panic hotkey event')
  if ($hit.Count -gt 0) { return $true }
  return $false
}

function Format-PanicKeyLanding {
  param($landed)
  if ($null -eq $landed) { return 'NOT MEASURED - no stderr log to read' }
  if ($landed) { return 'landed - the app logged a "panic hotkey event" line' }
  return 'NOT landed - the app logged no "panic hotkey event" line at all'
}

function Get-LockScreenObservation {
  # An observation, not a cause. It names what lock-screen processes are running at the
  # moment of the check so the next reader has something measured to look at; it does not
  # claim that any of them is why a keystroke did not arrive.
  $seen = @(Get-Process LogonUI, LockApp -ErrorAction SilentlyContinue)
  if (-not $seen.Count) { return 'no LogonUI/LockApp process is running' }
  return ($seen | ForEach-Object { "$($_.ProcessName) (pid $($_.Id))" }) -join ', '
}

# Smoke-test the release exe: launch it, find the companion port it bound,
# verify /api/handshake, then close it again.
#
# Two things this script used to get wrong, and both are the same disease as the rest
# of #80 - a check that reports success while it measured nothing:
#
#   * `SMOKE FAIL` printed and then exited **0**, so the caller could not tell a
#     handshake that answered from one that said nothing. Now the verdict is an exit
#     code, and the parent (verify-artifact.ps1) reads it: 0 passed, 1 failed,
#     4 not measured.
#   * it never checked whether the exe it launched sits beside a real `flow.cfg`. If
#     one is there, the process attaches that folder as its library - so the smoke
#     step runs against someone's actual vault. That is acceptable *only* while the
#     handshake reports the vault locked, because a locked vault answers nothing about
#     library content. So that is now a checked condition, printed either way.
#   * #116: it chose the process to measure by image name (`Get-Process GoonFlow |
#     Select -First 1`) after discarding the process it launched, so a copy that handed off
#     to an already-running instance would have printed that instance's handshake and
#     stopped that instance. The launched pid is used now, and a pid that vanished is
#     `not measured` (exit 4).
param(
  [string]$Exe = 'C:\Source\TheGoonFlow\target\release\GoonFlow.exe'
)
$ErrorActionPreference = 'Continue'
if (-not (Test-Path $Exe)) { Write-Output "FAIL: no exe at $Exe"; exit 1 }
# The same rule as panic-tap-test.ps1: it refuses to run beside an instance it did not start.
# Two reasons now, and #116 sharpened the second. (a) The release artifact and a debug build
# share the image name, so a run that stopped "a GoonFlow" could buy "smoke OK" by closing
# someone else's session. (b) The app is single-instance by identifier, not by folder: with an
# instance already up, the copy launched here hands off and exits, so there is no process of
# this run's to measure - any handshake would come from the other instance and be credited to
# this exe.
$foreign = @(Get-Process GoonFlow -ErrorAction SilentlyContinue)
if ($foreign.Count) {
  Write-Output "NOT MEASURED: GoonFlow already running (pid $($foreign.Id -join ', ')) - the app is single-instance, so this run's copy would hand off to it and any handshake would come from a process this run did not start. Close that instance first."
  exit 4
}

$cfgFile = Join-Path (Split-Path $Exe -Parent) 'flow.cfg'
if (Test-Path $cfgFile) {
  Write-Output "note: flow.cfg beside the exe -> this run attaches $(Split-Path $Exe -Parent) as its library folder"
} else {
  Write-Output 'note: no flow.cfg beside the exe - the process starts with no library attached'
}

$p = Start-Process $Exe -PassThru
Start-Sleep -Seconds 6
# #116: the handshake has to belong to the process this run started. The app is
# single-instance by identifier, not by folder, so a copy launched while an instance is
# already up hands off and exits - measured today as "Q1 launched pid 8076 / windows:
# (empty) / NO titled window" in close-exit-test.ps1. Choosing a pid by image name would
# then credit another process's handshake to this exe, and stop that process at the end.
if (-not (Get-Process -Id $p.Id -ErrorAction SilentlyContinue)) {
  Write-Output "NOT MEASURED: pid $($p.Id) exited right after launching - a GoonFlow instance was already running, so this copy handed off to it. Anything answered from here on comes from a process this run did not start."
  exit 4
}
$proc = Get-Process -Id $p.Id
if (-not $proc) { Write-Output 'FAIL: process not running'; exit 1 }
$conns = Get-NetTCPConnection -OwningProcess $proc.Id -State Listen -ErrorAction SilentlyContinue
if (-not $conns) { Write-Output 'FAIL: no listener found'; Stop-Process -Id $proc.Id; exit 1 }
$port = ($conns | Where-Object { $_.LocalAddress -eq '127.0.0.1' } | Select-Object -First 1).LocalPort
Write-Output "companion port: $port"
$body = curl.exe -s --max-time 5 "http://127.0.0.1:$port/api/handshake"
Write-Output "handshake: $body"
Stop-Process -Id $proc.Id -ErrorAction SilentlyContinue

if ($body -notmatch 'TheGoonFlow') { Write-Output 'SMOKE FAIL: handshake did not name the app'; exit 1 }
# The one thing that makes this run safe to do at all: nothing in a library is readable
# while the vault is locked, so `locked: true` is not a nicety, it is the guarantee.
if ($body -notmatch '"locked"\s*:\s*true') {
  Write-Output 'SMOKE FAIL: the handshake does not report the vault locked - a smoke run must not be able to read library content'
  exit 1
}
Write-Output 'SMOKE OK (handshake names the app, vault reported locked - no library content was read)'
exit 0

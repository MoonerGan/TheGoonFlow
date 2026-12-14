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
param(
  [string]$Exe = 'C:\Source\TheGoonFlow\target\release\GoonFlow.exe'
)
$ErrorActionPreference = 'Continue'
if (-not (Test-Path $Exe)) { Write-Output "FAIL: no exe at $Exe"; exit 1 }
# The same rule as panic-tap-test.ps1: this script finds "a GoonFlow" by image name and
# stops it at the end, and the release artifact and a debug build share that name. So it
# refuses to run beside an instance it did not start - otherwise "smoke OK" is bought by
# closing someone else's session, possibly the artifact under a field round.
$foreign = @(Get-Process GoonFlow -ErrorAction SilentlyContinue)
if ($foreign.Count) {
  Write-Output "NOT MEASURED: GoonFlow already running (pid $($foreign.Id -join ', ')) - this smoke run picks its process by image name and stops it at the end. Close that instance first."
  exit 4
}

$cfgFile = Join-Path (Split-Path $Exe -Parent) 'flow.cfg'
if (Test-Path $cfgFile) {
  Write-Output "note: flow.cfg beside the exe -> this run attaches $(Split-Path $Exe -Parent) as its library folder"
} else {
  Write-Output 'note: no flow.cfg beside the exe - the process starts with no library attached'
}

Start-Process $Exe
Start-Sleep -Seconds 6
$proc = Get-Process GoonFlow -ErrorAction SilentlyContinue | Select-Object -First 1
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

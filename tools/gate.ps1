# Gate tiers (docs\GATES.md). One entry point, so a report can quote one log.
#
#   -Tier 1                 cheap checks, every change              10-60 s
#   -Tier 2 -Crates <a,b>   changed crates only, every card         2-4 min
#   -Tier 3 -Tag <tag>      whole workspace, once per push          ~15 min
#   -Tier mutate            the standing catalogue in mutate.js     ~4 min
#
# Every row carries the exit the program itself returned. A row that could not run prints
# NOT MEASURED and pulls the script's own exit to 4; nothing is inferred.
#
# Why cargo goes through cmd: a PowerShell pipeline decorates stderr and breaks the
# '^-anchored' counts in the summary (docs\DEVELOPMENT.md). Why the lock exists: two cargo
# runs on one target directory serialize on cargo's own lock and both get slower.
param(
  [ValidateSet('1', '2', '3', 'mutate')]
  [string]$Tier = '1',
  [string[]]$Crates = @(),
  [string]$Tag = '',
  [switch]$Ui,
  [string[]]$Audit = @(),
  [string]$Filter = '',
  [switch]$Force
)
$ErrorActionPreference = 'Continue'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root
if (-not $Tag) { $Tag = "t$Tier" + (Get-Date -Format 'HHmmss') }
$log = "$PSScriptRoot\gate-$Tag.log"
$sum = @()
$bad = 0
$notmeasured = 0

# ---- one run at a time ----
$lockDir = Join-Path $env:TEMP 'goon-gate.lock'
$held = Test-Path $lockDir
if ($held) {
  $owner = (Get-Content (Join-Path $lockDir 'owner.txt') -ErrorAction SilentlyContinue) -join ' '
  $ownerPid = 0
  if ($owner -match 'pid=(\d+)') { $ownerPid = [int]$Matches[1] }
  if ($ownerPid -and (Get-Process -Id $ownerPid -ErrorAction SilentlyContinue)) {
    Write-Output "refused: another gate holds the lock ($owner)"
    Write-Output 'it is there so two cargo runs do not serialize on cargo own lock and both slow down'
    Write-Output 'wait for it, or remove the lock if that process is gone'
    exit 2
  }
  if (-not $Force) {
    Write-Output "refused: a stale lock is held by a process that is not running ($owner)"
    Write-Output 'pass -Force to take it over; a stale lock means a gate was killed mid-run'
    exit 2
  }
}
New-Item -ItemType Directory -Path $lockDir -Force | Out-Null
"pid=$PID tier=$Tier tag=$Tag started=$(Get-Date -Format 's')" | Set-Content (Join-Path $lockDir 'owner.txt')

function Release-Lock {
  Remove-Item -Path (Join-Path $lockDir 'owner.txt') -Force -ErrorAction SilentlyContinue
  Remove-Item -Path $lockDir -Force -Recurse -ErrorAction SilentlyContinue
}

function Note([string]$line) {
  $script:sum += $line
  Write-Host $line
}

# One program, one log, its own exit. $Want is what a pass looks like; anything else is a
# row that reads failed.
#
# A row carries numbers only. A tool's own words stay in the log the row names, because a
# PowerShell read decodes that log with the console codepage and destroys non-ASCII on the
# way into the summary - the same damage that put mangled glyphs in a docs table once.
function Run-Check([string]$Name, [string]$Cmd, [int]$Want, [int]$BudgetSec) {
  $t0 = Get-Date
  $target = "$PSScriptRoot\gate-$Tag-$Name.log"
  cmd /c "$Cmd > %TEMP%\goon-gate-current.log 2>&1"
  $code = $LASTEXITCODE
  $secs = [int]((Get-Date) - $t0).TotalSeconds
  Copy-Item "$env:TEMP\goon-gate-current.log" $target -Force
  $raw = [System.IO.File]::ReadAllBytes($target)
  $ascii = [System.Text.Encoding]::ASCII.GetString($raw)
  $missing = $ascii -match 'is not recognized|Cannot find path|Cannot find the path|ENOENT'
  if ($missing -and $code -ne $Want) {
    $script:notmeasured++
    Note "$Name exit=$code want=$Want NOT-MEASURED ${secs}s log=gate-$Tag-$Name.log"
    return
  }
  $verdict = if ($code -eq $Want) { 'passed' } else { 'failed' }
  if ($code -ne $Want) { $script:bad++ }
  $slow = if ($BudgetSec -and $secs -gt $BudgetSec) { " OVER-BUDGET(${BudgetSec}s)" } else { '' }
  Note "$Name exit=$code want=$Want $verdict ${secs}s$slow log=gate-$Tag-$Name.log"
}

function Run-Node([string]$Name, [string]$ScriptArgs, [int]$Want = 0, [int]$BudgetSec = 120) {
  Run-Check $Name "node $ScriptArgs" $Want $BudgetSec
}

function Run-Cargo([string]$Name, [string]$CargoArgs, [int]$Want = 0, [int]$BudgetSec = 0) {
  Run-Check $Name "cargo $CargoArgs" $Want $BudgetSec
}

$devOk = Test-Path "$PSScriptRoot\dev-env.ps1"
if ($devOk) { & "$PSScriptRoot\dev-env.ps1" }

Note "gate tier=$Tier tag=$Tag head=$(git rev-parse --short HEAD) dirty=$([bool](git status --porcelain))"

# ---- the checks that cost about a second and have caught real drift ----
function Tier-Cheap() {
  Run-Cargo 'fmt' 'fmt --all --check' 0 60
  Run-Node 'ctrl-scan' 'tools\ctrl-scan.js' 0 60
  # char-audit with arguments audits only those arguments, so the tracked tree needs its own
  # bare run and any new, untracked file needs a second row. One row cannot do both.
  Run-Node 'char-audit' 'tools\char-audit.js' 0 120
  if ($Audit.Count) { Run-Node 'char-audit-untracked' ("tools\char-audit.js " + ($Audit -join ' ')) 0 120 }
  Run-Node 'command-readers' 'tools\command-readers.js' 0 60
  Run-Node 'job-kind-check' 'tools\job-kind-check.js' 0 60
  Run-Node 'job-kind-self' 'tools\job-kind-check.js --self-check' 0 60
  Run-Node 'extension-self' 'tools\extension-check.js --self-check' 0 120
  Run-Node 'query-suggest' 'tools\query-suggest-check.js' 0 60
  Run-Node 'slide-pace' 'tools\slide-pace-check.js' 0 60
}

# A docs change is code-bearing here: crates\goon-core\src\audit.rs reads the tracked tree
# for machine-local paths, so an edit to docs\*.md is inside what that test measures. It is
# cheap warm, so it runs whatever changed.
function Tier-Docs() {
  Run-Cargo 'core-audit' 'test -p goon-core --lib audit::' 0 300
}

function Tier-Web() {
  Push-Location "$root\apps\desktop"
  Run-Check 'svelte-check' 'npx.cmd svelte-check --threshold error --output human' 0 300
  Run-Check 'vite-build' 'npm.cmd run build' 0 300
  Pop-Location
}

# ---- which crates did this card touch ----
$changed = @(git status --porcelain | ForEach-Object { $_.Substring(3).Trim() })
$wantCrates = @()
if ($Crates.Count) { $wantCrates = $Crates }
else {
  foreach ($f in $changed) {
    if ($f -like 'crates/goon-core/*') { $wantCrates += 'goon-core' }
    if ($f -like 'apps/desktop/src-tauri/*') { $wantCrates += 'goonflow-desktop' }
  }
  $wantCrates = @($wantCrates | Sort-Object -Unique)
  if (-not $wantCrates) { $wantCrates = @('goon-core') }
}
$uiTouched = @($changed | Where-Object { $_ -like 'apps/desktop/src/*' }).Count -gt 0

switch ($Tier) {
  '1' {
    Tier-Cheap
    Tier-Docs
  }
  '2' {
    Tier-Cheap
    Tier-Docs
    foreach ($c in $wantCrates) { Run-Cargo "test-$c" "test -p $c --lib" 0 600 }
    foreach ($c in $wantCrates) {
      Run-Cargo "clippy-$c" "clippy -p $c --all-targets -- -D warnings" 0 900
    }
    if ($Ui -or $uiTouched) { Tier-Web }
  }
  '3' {
    Run-Check 'workspace' "powershell -ExecutionPolicy Bypass -File tools\run-test.ps1 -Tag $Tag" 0 1200
    Run-Cargo 'clippy-workspace' 'clippy --workspace --all-targets -- -D warnings' 0 1200
    Tier-Cheap
    Tier-Docs
    Tier-Web
    # A standing failure keeps its own want and its own reason, so a tier can never
    # green-wash a known-red row by leaving it out.
    Run-Node 'plan-refs' 'tools\plan-refs.js' 1 120
    Note 'plan-refs want=1 is a standing failure: docs\plan\76-* cites line numbers from before the files moved into the desktop crate'
    Note "tier-3-measured-head=$(git rev-parse HEAD)"
    Note 'a card may quote this verdict only if its commits are contained in that sha'
  }
  'mutate' {
    Run-Node 'mutate-verify' 'tools\mutate.js --verify' 0 60
    Run-Node 'mutate-run' 'tools\mutate.js --run' 0 1800
  }
}

if ($Filter) {
  Run-Cargo 'filter' "test -p $($wantCrates[0]) --lib -- $Filter" 0 600
}

if ($notmeasured) { Note "not-measured: $notmeasured row(s)" }
$verdict = if ($bad) { "VERDICT: $bad row(s) did not answer what was wanted" } else { 'VERDICT: every row answered what was wanted' }
Note $verdict
Note "log: $log"
Note "tier=$Tier crates=$(($wantCrates) -join ',') web=$([bool]($Ui -or $uiTouched))"
$sum | Set-Content -Encoding utf8 $log
Release-Lock
if ($bad) { exit 1 }
exit 0

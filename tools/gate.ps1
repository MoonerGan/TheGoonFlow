# Gate tiers (docs\GATES.md). One entry point, so a report can quote one log.
#
#   -Tier 1                 cheap checks, every change              10-60 s
#   -Tier 2 -Crates <a,b>   changed crates only, every card         2-4 min
#   -Tier 3 -Tag <tag>      whole workspace, once per push          ~15 min
#   -Tier mutate            the standing catalogue in mutate.js     ~4 min
#
# Every row carries the exit the program itself returned, and a number pulled out of that
# program's own log by an ASCII-only pattern (a `#` prefix counts matches instead of taking a
# group). A row that could not be measured prints NOT MEASURED or data=NONE-FOUND and pulls
# the script's own exit to 4; a row that answered wrong pulls it to 1. Nothing is inferred.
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
function Run-Check([string]$Name, [string]$Cmd, [int]$Want, [int]$BudgetSec, [string]$Pattern, [string]$DataFile) {
  $t0 = Get-Date
  $target = "$PSScriptRoot\gate-$Tag-$Name.log"
  # One rolling raw file, replaced by the next check rather than one copy per check: a cargo
  # test stream is 99.8 % one known-noise line (#117 measured it), and copying it per check
  # wrote a 303 MB log for a single crate run. The raw answer stays readable until the next
  # check overwrites it, and the human log is the filtered half of it.
  $rawFile = Join-Path $env:TEMP 'goon-gate-raw.log'
  Remove-Item $rawFile -Force -ErrorAction SilentlyContinue
  cmd /c "$Cmd > %TEMP%\goon-gate-raw.log 2>&1"
  $code = $LASTEXITCODE
  $secs = [int]((Get-Date) - $t0).TotalSeconds
  if (-not (Test-Path $rawFile)) {
    $script:notmeasured++
    Note "$Name exit=$code want=$Want NOT-MEASURED ${secs}s no log was written log=gate-$Tag-$Name.log"
    return
  }
  $rawBytes = [System.IO.File]::ReadAllBytes($rawFile)
  $ascii = [System.Text.Encoding]::ASCII.GetString($rawBytes)
  # "Program missing" is only what the shell says about a command it could not start. A tool's
  # own honest message may name ENOENT while doing its job - char-audit does exactly that when a
  # named path cannot be opened, and calling that NOT-MEASURED hid a row that had genuinely
  # failed (measured 2026-12-31: exit 2 wanted 0, reported NOT-MEASURED, tier answered 4).
  $missing = $ascii -match "is not recognized|Cannot find (the )?path|The term '.*' is not recognized"
  # A number is worth carrying in the row: it is ASCII, so it survives this console, and it is
  # what a card comment quotes. Three shapes:
  #   'pat'   the groups of the first match
  #   '#pat'  how many lines match, for a check that prints one line per case
  #   '+pat'  each group summed over every match, for cargo's per-crate `test result:` rows
  # $DataFile reads the numbers out of a file the program wrote itself, for a command whose own
  # stdout is only a pointer to that file (run-test.ps1 prints four lines and the counts to a
  # summary file, which is why a Tier-3 workspace row once answered data=NONE-FOUND).
  $src = $ascii
  $fromFile = ''
  if ($DataFile) {
    $dp = Join-Path $root $DataFile
    if (Test-Path $dp) {
      $src = [System.Text.Encoding]::ASCII.GetString([System.IO.File]::ReadAllBytes($dp))
      $fromFile = ' data-from=' + $DataFile
    } else {
      $src = ''
      $fromFile = ' data-from=' + $DataFile + '-MISSING'
    }
  }
  $data = ''
  if ($Pattern) {
    $mode = $Pattern[0]
    $rx = if ($mode -eq '#' -or $mode -eq '+') { $Pattern.Substring(1) } else { $Pattern }
    $m = [regex]::Matches($src, $rx)
    if (-not $m.Count) {
      $data = ' data=NONE-FOUND'
      # A row that also failed its exit is already counted as failed; counting it again as
      # not-measured would make one bad row pull the tier two ways. This only counts when the
      # exit was right and the number still could not be read.
      if ($code -eq $Want) { $script:notmeasured++ }
    } elseif ($mode -eq '#') {
      $data = ' data=' + $m.Count
    } elseif ($mode -eq '+') {
      $totals = @()
      for ($gi = 1; $gi -lt $m[0].Groups.Count; $gi++) {
        $s = 0
        foreach ($x in $m) {
          $v = 0
          if ([int]::TryParse($x.Groups[$gi].Value, [ref] $v)) { $s += $v } else { $s = -1; break }
        }
        $totals += $s
      }
      $data = ' data=' + ($totals -join ' ')
    } else {
      $g = @($m[0].Groups) | Select-Object -Skip 1 | ForEach-Object { $_.Value }
      $data = ' data=' + ($g -join ' ')
    }
  }
  # The log a person reads. Over 64 KB the raw stream goes through the repo's own noise filter
  # (#117), which keeps the verdict rows, the error blocks and a tail; a whole cargo test stream
  # is 99.8 % one repeated line, and copying it cost a 303 MB log for one crate run.
  $logNote = ''
  if ($rawBytes.Length -gt 65536) {
    & node "$PSScriptRoot\test-log-filter.js" $rawFile $target $Tag $code 2>&1 | Out-Null
    if ($LASTEXITCODE -gt 3) {
      Copy-Item $rawFile $target -Force
      $logNote = ' log-filter-did-not-run'
    } else {
      $logNote = ' log-filtered'
    }
  } else {
    Copy-Item $rawFile $target -Force
  }
  if ($missing -and $code -ne $Want) {
    $script:notmeasured++
    Note "$Name exit=$code want=$Want NOT-MEASURED ${secs}s$logNote log=gate-$Tag-$Name.log"
    return
  }
  $verdict = if ($code -eq $Want) { 'passed' } else { 'failed' }
  if ($code -ne $Want) { $script:bad++ }
  $slow = if ($BudgetSec -and $secs -gt $BudgetSec) { " OVER-BUDGET(${BudgetSec}s)" } else { '' }
  Note "$Name exit=$code want=$Want $verdict ${secs}s$slow$data$fromFile$logNote log=gate-$Tag-$Name.log"
}

function Run-Node([string]$Name, [string]$ScriptArgs, [int]$Want = 0, [int]$BudgetSec = 120, [string]$Pattern) {
  Run-Check $Name "node $ScriptArgs" $Want $BudgetSec $Pattern ''
}

function Run-Cargo([string]$Name, [string]$CargoArgs, [int]$Want = 0, [int]$BudgetSec = 0, [string]$Pattern) {
  Run-Check $Name "cargo $CargoArgs" $Want $BudgetSec $Pattern
}

# A clippy row is worth carrying the crates it re-checked: a run that checked 19 crates in
# 9 s is a warm cache, and a run that checked none is a cached no-op. Neither is a fresh
# verdict, and the number is what shows that.
function Run-Clippy([string]$Name, [string]$CargoArgs, [int]$BudgetSec = 900) {
  Run-Check $Name "cargo $CargoArgs" 0 $BudgetSec 'Finished .* in ([^\r\n]+)'
  # Counted from the raw stream, not from the filtered log: the filter keeps verdict rows and a
  # tail, so a cold clippy run would report far fewer crates re-checked than it really did.
  $rawFile = Join-Path $env:TEMP 'goon-gate-raw.log'
  $ascii = [System.Text.Encoding]::ASCII.GetString([System.IO.File]::ReadAllBytes($rawFile))
  $checked = ([regex]::Matches($ascii, '(?m)^\s*(Checking |Compiling )')).Count
  $at = $script:sum.Count - 1
  $script:sum[$at] = $script:sum[$at] + " crates-checked=$checked"
}

$devOk = Test-Path "$PSScriptRoot\dev-env.ps1"
if ($devOk) { & "$PSScriptRoot\dev-env.ps1" }

# `powershell -File tools\gate.ps1 -Audit a,b,c` arrives as ONE string holding commas: -File
# does not parse PowerShell array syntax. Split here, or a four-file request audits nothing.
$auditFiles = @()
foreach ($a in $Audit) {
  foreach ($p in ($a -split '[,;]')) {
    $t = $p.Trim().Trim('"').Replace('\', '/')
    if ($t) { $auditFiles += $t }
  }
}

Note "gate tier=$Tier tag=$Tag head=$(git rev-parse --short HEAD) dirty=$([bool](git status --porcelain))"

$RESULT = 'test result: \w+\. (\d+) passed; (\d+) failed; (\d+) ignored'
# The same rows summed: cargo prints one `test result:` line per crate, and a Tier-3 row that
# carries one `passed failed ignored` triple across all of them is what a card comment quotes.
# A single-crate row gives the same answer either way.
$SUMMARY = "+$RESULT"
$PLANREFS = '(\d+) failed, (\d+) not measured'
$AUDITED = '(\d+) file\(s\) audited[\s\S]*?(CLEAN|line\(s\) to inspect)'

# ---- the checks that cost about a second and have caught real drift ----
function Tier-Cheap() {
  Run-Cargo 'fmt' 'fmt --all --check' 0 60
  Run-Node 'ctrl-scan' 'tools\ctrl-scan.js' 0 60 'CLEAN in (\d+) changed file'
  # char-audit with arguments audits only those arguments, so the tracked tree needs its own
  # bare run and any new, untracked file needs a second row. One row cannot do both. A named
  # path that cannot be opened now answers exit 2, so a typo cannot pass as CLEAN.
  Run-Node 'char-audit' 'tools\char-audit.js' 0 120 $AUDITED
  if ($auditFiles.Count) {
    Run-Node 'char-audit-named' ("tools\char-audit.js " + ($auditFiles -join ' ')) 0 120 $AUDITED
  }
  Run-Node 'command-readers' 'tools\command-readers.js' 0 60 '(\d+) registered commands'
  Run-Node 'job-kind-check' 'tools\job-kind-check.js' 0 60 '(\d+) assertions OK'
  # This one prints a line per doctored copy rather than a total, so the row counts the lines.
  Run-Node 'job-kind-self' 'tools\job-kind-check.js --self-check' 0 60 '#break \d+ .*answered exit 1'
  Run-Node 'extension-self' 'tools\extension-check.js --self-check' 0 120 '(\d+)/(\d+) guard cases OK'
  # The byte rule in the audit (#138) is only as good as the copies it doctores itself, so the
  # guard runs in the gate rather than being remembered.
  Run-Node 'char-self' 'tools\char-audit.js --self-check' 0 120 '(\d+)/(\d+) guard cases OK'
  # A heading with nothing under it is a lost section body: this found 37 lines of house rules
  # that a docs round deleted on 2026-12-21 and eleven days of rounds did not notice.
  Run-Node 'doc-headings' 'tools\doc-headings.js' 0 60 '(\d+) file\(s\) audited'
  Run-Node 'doc-headings-self' 'tools\doc-headings.js --self-check' 0 120 '(\d+)/(\d+) guard cases OK'
  # The wire sweep itself answers 4 while any key has no reader, which is the finding this card
  # exists to print, so the row carries the guard run: a stable count of doctored fixtures that the
  # sweep can still tell a wire key from a Rust field, a mirror, a comment, and a row it never read.
  Run-Node 'wire-readers' 'tools\wire-readers.js --self-check' 0 120 '(\d+)/(\d+) guard cases OK'
  Run-Node 'query-suggest' 'tools\query-suggest-check.js' 0 60 '(\d+) arithmetic cases OK'
  Run-Node 'slide-pace' 'tools\slide-pace-check.js' 0 60 '(\d+) assertions OK'
}

# A docs change is code-bearing here: crates\goon-core\src\audit.rs reads the tracked tree
# for machine-local paths, so an edit to docs\*.md is inside what that test measures. It is
# cheap warm, so it runs whatever changed.
function Tier-Docs() {
  Run-Cargo 'core-audit' 'test -p goon-core --lib audit::' 0 300 $RESULT
}

function Tier-Web() {
  Push-Location "$root\apps\desktop"
  Run-Check 'svelte-check' 'npx.cmd svelte-check --threshold error --output human' 0 300 'found (\d+) errors and (\d+) warnings'
  Run-Check 'vite-build' 'npm.cmd run build' 0 300 'index-([A-Za-z0-9\-_]+)\.js\s+(\S+)'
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
    foreach ($c in $wantCrates) { Run-Cargo "test-$c" "test -p $c --lib" 0 600 $SUMMARY }
    foreach ($c in $wantCrates) {
      Run-Clippy "clippy-$c" "clippy -p $c --all-targets -- -D warnings" 900
    }
    if ($Ui -or $uiTouched) { Tier-Web }
  }
  '3' {
    Run-Check 'workspace' "powershell -ExecutionPolicy Bypass -File tools\run-test.ps1 -Tag $Tag" 0 1200 $SUMMARY 'tools\last-test-summary.txt'
    Run-Clippy 'clippy-workspace' 'clippy --workspace --all-targets -- -D warnings' 1200
    Tier-Cheap
    Tier-Docs
    Tier-Web
    # A standing failure keeps its own want and its own reason, so a tier can never
    # green-wash a known-red row by leaving it out.
    Run-Node 'plan-refs' 'tools\plan-refs.js' 1 120 $PLANREFS
    Note 'plan-refs want=1 is a standing failure: docs\plan\76-* cites line numbers from before the files moved into the desktop crate'
    Note "tier-3-measured-head=$(git rev-parse HEAD)"
    Note 'a card may quote this verdict only if its commits are contained in that sha'
  }
  'mutate' {
    Run-Node 'mutate-verify' 'tools\mutate.js --verify' 0 60 '(\d+)/(\d+) cases anchorable, (\d+) stale'
    Run-Node 'mutate-self' 'tools\mutate.js --self-check' 0 60 '(\d+)/(\d+) self-check guards OK'
    Run-Node 'mutate-run' 'tools\mutate.js --run' 0 1800 '(\d+) fired, (\d+) measured, (\d+) in this run'
  }
}

if ($Filter) {
  Run-Cargo 'filter' "test -p $($wantCrates[0]) --lib -- $Filter" 0 600
}

if ($notmeasured) { Note "not-measured: $notmeasured row(s)" }
$verdict = if ($bad) {
  "VERDICT: $bad row(s) did not answer what was wanted"
} elseif ($notmeasured) {
  "VERDICT: INCOMPLETE - $notmeasured row(s) could not be measured, so nothing is claimed about them"
} else {
  'VERDICT: every row answered what was wanted'
}
Note $verdict
Note "log: $log"
Note "tier=$Tier crates=$(($wantCrates) -join ',') web=$([bool]($Ui -or $uiTouched))"
$sum | Set-Content -Encoding utf8 $log
Release-Lock
if ($bad) { exit 1 }
if ($notmeasured) { exit 4 }
exit 0

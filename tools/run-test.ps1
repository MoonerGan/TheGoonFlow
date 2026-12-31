# one-shot: dev env + cargo test (#117).
#
# The whole cargo stream goes to tools\cargo-test-raw.log, which the next run overwrites, so the
# untouched answer is there until then and costs disk once instead of once per tag. The file that
# keeps the tag's name, tools\cargo-test-<tag>.log, is what a person reads: the verdict rows, the
# error blocks under them, and a tail. tools\test-log-filter.js writes it, drops the standing
# noise named in tools\test-noise.txt, and says whether the result fits its size budget.
#
# tools\last-test-summary.txt holds pass/fail counts copied straight out of cargo's own output, so
# any test claim in a report can be checked against a file.
param(
  [string]$tag = 'm56',
  [string]$filter = '',
  [int]$budgetMB = 5
)
$ErrorActionPreference = 'Continue'
if ($tag -eq 'raw') {
  Write-Output 'refused: -tag raw would overwrite the raw stream with its own verdict log'
  exit 2
}
& "$PSScriptRoot\dev-env.ps1"
Set-Location "$PSScriptRoot\.."
$raw = "$PSScriptRoot\cargo-test-raw.log"
$log = "$PSScriptRoot\cargo-test-$tag.log"
if ($filter) {
  cargo test --workspace --all-targets -- --nocapture $filter 2>&1 | Out-File -Encoding utf8 $raw
} else {
  cargo test --workspace --all-targets 2>&1 | Out-File -Encoding utf8 $raw
}
$exit = $LASTEXITCODE

$filtOut = @(node "$PSScriptRoot\test-log-filter.js" $raw $log $tag $exit ($budgetMB * 1MB))
$filt = $LASTEXITCODE

Write-Output "cargo exit=$exit filter exit=$filt"
Write-Output "verdict log: $log"
Write-Output "raw stream:  $raw  (overwritten by the next run)"

$results = @(Get-Content $log | Select-String -Pattern '^test result:' | ForEach-Object { $_.Line })
$errors  = @(Get-Content $log | Select-String -Pattern '^(error|error\[)' | ForEach-Object { $_.Line })
$budget  = @($filtOut | Select-String -Pattern '^# (log budget|dropped|raw stream|kept)')
@(
  "tag: $tag"
  "cargo test --workspace exit: $exit"
  "log filter exit: $filt (0 within budget, 3 over budget, 2 nothing to read)"
  "test result lines:"
  $results
  "compile errors: $(if ($errors.Count) { $errors[0] } else { 'none' })"
  $budget
  "verdict log: $log"
  "raw stream: $raw"
) | Set-Content -Encoding utf8 "$PSScriptRoot\last-test-summary.txt"

if ($filt -ne 0) { exit $filt }
exit $exit

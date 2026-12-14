# Re-verify a built artifact as a unit, and report what was actually measured.
#
# #80 changed the shape of this script's output on purpose. It used to print four
# sections in a row and end with "processes left = 0", which read like a verdict but
# was not one: steps 1 and 2 ignored their child's exit code, step 1's child printed
# "SMOKE FAIL" and exited 0 anyway, step 2's child had no pass/fail signal at all, and
# step 3 printed "no flow.cfg appeared - skipping the API part" and then went green. So
# an artifact could be "verified" while one half never ran. That is the same defect as
# a build summary that records too little (#80 step 3), seen from the other side: a
# verifier that claims too much. Since this output is what the board quotes when a card
# closes, every check now reports one of three states and the summary counts them:
#
#   PASS           the check ran and its condition held
#   FAIL           the check ran and its condition did not hold
#   NOT MEASURED   the check could not run, or its condition is not this artifact's
#                  business - never a soft pass
#
# Exit code: 0 every check passed, 1 something failed, 4 nothing failed but at least
# one check was not measured. A run that skipped half its checks must not exit 0.
$ErrorActionPreference = 'Continue'
Set-Location C:\Source\TheGoonFlow
. 'C:\Source\TheGoonFlow\tools\asset-digests.ps1'
. 'C:\Source\TheGoonFlow\tools\check-report.ps1'
$git = 'C:\Program Files\Git\bin\git.exe'
$exe = 'C:\Source\TheGoonFlow\target\release\GoonFlow.exe'
$summary = 'C:\Source\TheGoonFlow\tools\last-build-summary.txt'
$assetRecord = 'C:\Source\TheGoonFlow\tools\last-build-assets.txt'
$exeShaRecord = 'C:\Source\TheGoonFlow\tools\last-exe-sha.txt'

"exe sha256 = " + $(if (Test-Path $exe) { (Get-FileHash $exe -Algorithm SHA256).Hash.ToUpper() } else { 'MISSING' })
"git tip    = " + (& $git -C C:\Source\TheGoonFlow rev-parse HEAD)
""

if (-not (Test-Path $exe)) {
  Report 'artifact present' 'fail' "no exe at $exe"
  ChecksLine
  exit 1
}

"=== 0. the exe must carry its own UI (no vite dev server) ==="
& 'C:\Source\TheGoonFlow\tools\webview-embedded-test.ps1' 2>&1 | Out-String -Width 200
if ($LASTEXITCODE -ne 0) {
  Report 'step 0 embedded UI' 'fail' 'the window is not served from the exe - do not hand this exe over'
  ChecksLine
  exit 1
}
Report 'step 0 embedded UI' 'pass' 'the window comes from tauri.localhost, not a dev server'

"=== 1. smoke on the release exe (window find + companion handshake) ==="
& 'C:\Source\TheGoonFlow\tools\smoke-release.ps1' 2>&1 | Out-String -Width 200
Report 'step 1 smoke' (StateOfChild $LASTEXITCODE) "smoke-release.ps1 exit $LASTEXITCODE"

"=== 2. close-the-window-exits + hide-persists + second launch hands off (scratch vault) ==="
& 'C:\Source\TheGoonFlow\tools\close-exit-test.ps1' 2>&1 | Out-String -Width 200
Report 'step 2 close/hide/handoff' (StateOfChild $LASTEXITCODE) "close-exit-test.ps1 exit $LASTEXITCODE"

"=== 3. panic tap on the scratch copy, and the companion API of that same copy ==="
$sandbox = Join-Path $env:TEMP 'goon-panic-sandbox'
New-Item -ItemType Directory -Force -Path $sandbox | Out-Null
Copy-Item $exe (Join-Path $sandbox 'GoonFlow.exe') -Force
Remove-Item (Join-Path $sandbox 'flow.cfg') -Force -ErrorAction SilentlyContinue
Start-Process -FilePath (Join-Path $sandbox 'GoonFlow.exe')
$cfg = $null
for ($i = 0; $i -lt 20 -and -not $cfg; $i++) {
  Start-Sleep -Seconds 2
  $f = Join-Path $sandbox 'flow.cfg'
  if (Test-Path $f) {
    $o = @{}
    foreach ($l in [System.IO.File]::ReadAllLines($f)) {
      # $j, not $i: the original copied the outer retry counter into the value slice, so
      # a flow.cfg found on the 6th wait parsed every value six characters off. The
      # port it then asked was garbage, and the step still went green - which is the
      # whole #80 pattern in one character.
      $j = $l.IndexOf('='); if ($j -gt 0) { $o[$l.Substring(0, $j)] = $l.Substring($j + 1) }
    }
    $cfg = $o
  }
}
if (-not $cfg) {
  # This used to print a sentence and go green. The API half of this step has never
  # run in that case, so it is reported as what it is.
  Report 'step 3a companion API (scratch copy)' 'not-measured' 'no flow.cfg appeared within 40 s, so there was no companion port to ask'
}
else {
  "scratch companion port = $($cfg.api_port)"
  $hs = curl.exe -s --max-time 5 "http://127.0.0.1:$($cfg.api_port)/api/handshake"
  "scratch handshake: $hs"
  if ($hs -match 'TheGoonFlow' -and $hs -match '"locked"\s*:\s*true') {
    Report 'step 3a companion API (scratch copy)' 'pass' 'handshake names the app and reports the vault locked'
  }
  else {
    Report 'step 3a companion API (scratch copy)' 'fail' 'the scratch instance answered no handshake, or answered it with the vault unlocked'
  }
}
Get-Process GoonFlow -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Seconds 2
# The haptics half runs on the copy in the sandbox, not on target\release: that is what
# this step has always claimed to do. It is done after the instance above is stopped,
# because the panic key is a global hotkey and tapping it in a session this script did
# not open would hide someone else's window.
& 'C:\Source\TheGoonFlow\tools\panic-tap-test.ps1' -Exe (Join-Path $sandbox 'GoonFlow.exe') 2>&1 | Out-String -Width 200
Report 'step 3b panic tap' (StateOfChild $LASTEXITCODE) "panic-tap-test.ps1 exit $LASTEXITCODE"
Get-Process GoonFlow -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Seconds 2
"processes left = $((Get-Process GoonFlow -ErrorAction SilentlyContinue | Measure-Object).Count)"

"=== 4. the bytes: does the recorded build still describe this exe, and this tree? ==="
$shaNow = (Get-FileHash $exe -Algorithm SHA256).Hash.ToUpper()
if (Test-Path $exeShaRecord) {
  $shaRecorded = (Get-Content $exeShaRecord -Raw).Trim().ToUpper()
  if ($shaRecorded -eq $shaNow) {
    Report 'step 4a exe matches its record' 'pass' "sha256 $shaNow"
  }
  else {
    Report 'step 4a exe matches its record' 'fail' "on disk $shaNow, run-release recorded $shaRecorded - this exe was not produced by the last recorded build"
  }
}
else {
  Report 'step 4a exe matches its record' 'not-measured' "no $exeShaRecord - the exe was built by something that did not record a digest"
}

# The frontend half. Honest about what it can and cannot prove: it re-derives the
# digests of the files run-release recorded, so it catches a dist that changed after
# the build (the stale-embedded-UI hazard step 0 exists for). It does NOT open the exe,
# so it cannot say what bytes are inside it - only that the tree this exe is claimed to
# come from still hashes to the record.
if (Test-Path $assetRecord) {
  $recorded = Read-AssetRecord -Path $assetRecord
  $dist = 'C:\Source\TheGoonFlow\apps\desktop\dist'
  $nowLines = Get-AssetLines -Dist $dist
  $digRecorded = Get-AssetDigest -Lines $recorded
  $digNow = Get-AssetDigest -Lines $nowLines
  "frontend digest: recorded $digRecorded ($($recorded.Count) assets), this tree $digNow ($($nowLines.Count) assets)"
  $missing = @($recorded | Where-Object { $_ -notin $nowLines })
  $extra = @($nowLines | Where-Object { $_ -notin $recorded })
  if ($recorded.Count -eq 0) {
    Report 'step 4b embedded frontend digests' 'not-measured' "$assetRecord holds no asset lines (built before #80 step 3 landed)"
  }
  elseif ($missing.Count -eq 0 -and $extra.Count -eq 0) {
    Report 'step 4b embedded frontend digests' 'pass' "$($recorded.Count) assets unchanged since the build (the tree still hashes to the record; the exe itself is not opened by this check)"
  }
  else {
    Report 'step 4b embedded frontend digests' 'fail' "$($missing.Count) recorded asset(s) changed or gone, $($extra.Count) not in the record - the dist no longer matches the build that made this exe"
    foreach ($l in @($missing | Select-Object -First 6)) { "  changed/gone: $l" }
    foreach ($l in @($extra | Select-Object -First 6)) { "  new: $l" }
  }
}
else {
  Report 'step 4b embedded frontend digests' 'not-measured' "no $assetRecord - run-release recorded no per-asset digests for this build"
}

# Whether a sha can be re-derived from the commit at all. The measured case behind #80:
# the same commit built two different bundles because the working copies had CRLF while
# the blobs had LF, and `git status` stayed clean the whole time. So "clean tree" is not
# the condition; "working copies equal their blobs" is.
$crlf = @((& $git -C C:\Source\TheGoonFlow ls-files --eol) | Where-Object { $_ -match ' w/(crlf|mixed)' })
if ($crlf.Count -eq 0) {
  Report 'step 4c tree matches its blobs' 'pass' 'no tracked working copy disagrees with its blob, so a sha can name a commit'
}
else {
  Report 'step 4c tree matches its blobs' 'not-measured' "$($crlf.Count) tracked file(s) have a working copy that is not their blob (CRLF) - this artifact's sha describes this tree, not the commit; see #80"
  foreach ($l in @($crlf | Select-Object -First 6)) { "  $l" }
}
$statusOut = @(& $git -C C:\Source\TheGoonFlow status --porcelain)
if ($statusOut.Count -eq 0) {
  Report 'step 4d git status clean' 'pass' 'no tracked change, no untracked file'
}
else {
  Report 'step 4d git status clean' 'not-measured' "the tree holds $($statusOut.Count) change(s) - the build cannot be attributed to a commit"
  foreach ($l in @($statusOut | Select-Object -First 6)) { "  $l" }
}

""
ChecksLine
$code = ChecksExit
if ($code -eq 1) { "VERDICT: FAILED - at least one check ran and did not hold"; exit 1 }
if ($code -eq 4) { "VERDICT: NOT FULLY MEASURED - $script:unmeasured check(s) did not run or could not apply to this artifact; do not quote this run as a clean sign-off"; exit 4 }
"VERDICT: all checks passed"
exit 0

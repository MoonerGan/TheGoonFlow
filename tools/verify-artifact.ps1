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
if ($LASTEXITCODE -eq 1) {
  Report 'step 0 embedded UI' 'fail' 'the window is not served from the exe - do not hand this exe over'
  ChecksLine
  exit 1
}
# exit 4 means the child refused because a GoonFlow instance it did not start is already
# up. That is neither a pass nor a fail, so it counts as the third state rather than
# aborting the whole verification.
Report 'step 0 embedded UI' (StateOfChild $LASTEXITCODE) "webview-embedded-test.ps1 exit $LASTEXITCODE"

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
# Only processes this script started are ever stopped, and they are found by pid.
# This block used to end with `Get-Process GoonFlow | Stop-Process -Force`, which stops
# GoonFlow *by image name*: it would close the operator's own instance, including one
# in the middle of a field round. tools\probe-guard.js exists because no check may buy a
# green reading by closing a process it did not open, so the rule is enforced here too -
# anything still running that was not started here is named by pid and path and left alone.
$script:mine = @()
function Stop-Mine() {
  foreach ($i in $script:mine) { Stop-Process -Id $i -Force -ErrorAction SilentlyContinue }
  $script:mine = @()
  Start-Sleep -Seconds 2
}
function Report-Leftovers($label) {
  $all = @(Get-Process GoonFlow -ErrorAction SilentlyContinue)
  $other = @($all | Where-Object { $script:mine -notcontains $_.Id })
  $names = @($other | ForEach-Object {
    # A process that is on its way out has no readable Path, so say which of the two it
    # is instead of printing a bare "(path not readable)" that reads like a permissions bug.
    $where = try { if ($_.Path) { '(' + $_.Path + ')' } else { '(path not reported)' } }
    catch { '(already exiting - path not readable)' }
    "$($_.Id) $where"
  })
  $who = if ($script:mine.Count) { 'started here: ' + ($script:mine -join ', ') } else { 'started here: none' }
  $rest = if ($names.Count) { 'not started here: ' + ($names -join ', ') + ' - left alone' } else { 'no other GoonFlow process' }
  "  $label - $who / $rest"
}

$p3 = Start-Process -FilePath (Join-Path $sandbox 'GoonFlow.exe') -PassThru
$script:mine += $p3.Id
# The companion port is taken the way tools\smoke-release.ps1 takes it: the loopback
# listener owned by the pid this script started. The old code waited for a flow.cfg
# holding `api_port`, and that can never appear - flow.cfg is the JSON library pointer
# the app writes when a folder is chosen ({version, volume_label, drive_hint,
# path_on_volume}) and it has never carried a port. Step 3a therefore reported
# NOT MEASURED on every build, forever, with nothing to explain. There is a measurement
# now. The copy still has no flow.cfg beside it, which is the safe condition: no library
# folder is attached, so this run cannot read anyone's vault.
$port = $null
for ($i = 0; $i -lt 15 -and -not $port; $i++) {
  Start-Sleep -Seconds 2
  if (-not (Get-Process -Id $p3.Id -ErrorAction SilentlyContinue)) { break }
  $conns = @(Get-NetTCPConnection -OwningProcess $p3.Id -State Listen -ErrorAction SilentlyContinue |
             Where-Object { $_.LocalAddress -eq '127.0.0.1' })
  if ($conns) { $port = ($conns | Select-Object -First 1).LocalPort }
}
if (-not $port) {
  Report 'step 3a companion API (scratch copy)' 'not-measured' "pid $($p3.Id) opened no 127.0.0.1 listener within 30 s, so there was no companion port to ask"
}
else {
  "scratch companion port = $port (pid $($p3.Id), no flow.cfg beside the copy - no library folder attached)"
  $hs = curl.exe -s --max-time 5 "http://127.0.0.1:$port/api/handshake"
  "scratch handshake: $hs"
  if ($hs -match 'TheGoonFlow' -and $hs -match '"locked"\s*:\s*true') {
    Report 'step 3a companion API (scratch copy)' 'pass' 'handshake names the app and reports the vault locked, with no library folder attached'
  }
  else {
    Report 'step 3a companion API (scratch copy)' 'fail' 'the scratch instance answered no handshake, or answered it with the vault unlocked'
  }
}
Stop-Mine
Report-Leftovers 'after 3a'
# The haptics half runs on the copy in the sandbox, not on target\release: that is what
# this step has always claimed to do. It is done after the instance above is stopped,
# because the panic key is a global hotkey and tapping it in a session this script did
# not open would hide someone else's window.
& 'C:\Source\TheGoonFlow\tools\panic-tap-test.ps1' -Exe (Join-Path $sandbox 'GoonFlow.exe') 2>&1 | Out-String -Width 200
Report 'step 3b panic tap' (StateOfChild $LASTEXITCODE) "panic-tap-test.ps1 exit $LASTEXITCODE"
# Nothing is stopped here on purpose: panic-tap-test.ps1 stops the instance it opened, by
# pid. Whatever is still running is named in the next line and left alone, because
# stopping GoonFlow by image name is exactly how a verifier hides a stranger's session.
Report-Leftovers 'after 3b'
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
#
# Two different questions, and m103 showed this script conflating them: `ls-files --eol`
# reads **line endings** only, never content, and the record it produced said "working copy
# is not their blob: 0" while `git status` listed changed files. So each question gets its
# own line here, and neither one claims the other.
$crlf = @((& $git -C C:\Source\TheGoonFlow ls-files --eol) | Where-Object { $_ -match ' w/(crlf|mixed)' })
if ($crlf.Count -eq 0) {
  Report 'step 4c working copies are LF' 'pass' 'no tracked working copy has a CRLF or mixed working-copy line ending'
}
else {
  Report 'step 4c working copies are LF' 'not-measured' "$($crlf.Count) tracked file(s) have a CRLF or mixed working-copy line ending - this artifact's sha describes this tree, not the commit; see #80"
  foreach ($l in @($crlf | Select-Object -First 6)) { "  $l" }
}
$notHead = @(& $git -C C:\Source\TheGoonFlow diff --name-only HEAD)
if ($notHead.Count -eq 0) {
  Report 'step 4c2 tracked content matches HEAD' 'pass' 'no tracked file differs from HEAD, so a sha can name this commit and not only this folder'
}
else {
  $headList = ($notHead | Select-Object -First 6) -join ', '
  Report 'step 4c2 tracked content matches HEAD' 'not-measured' "$($notHead.Count) tracked file(s) differ from HEAD ($headList) - a sha built here names this folder, not the commit; see #80"
}
$statusOut = @(& $git -C C:\Source\TheGoonFlow status --porcelain)
if ($statusOut.Count -eq 0) {
  Report 'step 4d git status clean' 'pass' 'no tracked change, no untracked file'
}
else {
  Report 'step 4d git status clean' 'not-measured' "the tree holds $($statusOut.Count) change(s) - the build cannot be attributed to a commit"
  foreach ($l in @($statusOut | Select-Object -First 6)) { "  $l" }
}

# #80: can these bytes be attributed to a commit at all? The record used to hold a digest
# and a timestamp, so "this exe is <tip>" was a sentence nobody could check afterwards.
# A mismatch is NOT MEASURED rather than FAIL: it does not mean the artifact is wrong, it
# means this run cannot say it is the current commit's build. A sign-off run therefore has
# to be run-release + verify with nothing committed in between; anything else needs
# tools\clean-tree-build.ps1, which builds the commit in a fresh tree and compares.
$recTip = ''
if (Test-Path $summary) {
  $m = Select-String -Path $summary -Pattern '^git tip at build: ([0-9a-f]{7,40})' | Select-Object -First 1
  if ($m) { $recTip = $m.Matches[0].Groups[1].Value }
}
$nowTip = "$(& $git -C C:\Source\TheGoonFlow rev-parse HEAD)".Trim()
if ($recTip -eq '') {
  Report 'step 4e the record names a commit' 'not-measured' "last-build-summary.txt has no 'git tip at build' line - these bytes belong to a folder, not to a commit"
}
elseif ($recTip -eq $nowTip) {
  Report 'step 4e the record names a commit' 'pass' "built at $recTip and this tree is still at $recTip"
}
else {
  Report 'step 4e the record names a commit' 'not-measured' "the record says these bytes came from $recTip, this tree is at $nowTip - whether those two commits build the same bytes is what tools\clean-tree-build.ps1 measures, not this run"
}

""
ChecksLine
$code = ChecksExit
if ($code -eq 1) { "VERDICT: FAILED - at least one check ran and did not hold"; exit 1 }
if ($code -eq 4) { "VERDICT: NOT FULLY MEASURED - $script:unmeasured check(s) did not run or could not apply to this artifact; do not quote this run as a clean sign-off"; exit 4 }
"VERDICT: all checks passed"
exit 0

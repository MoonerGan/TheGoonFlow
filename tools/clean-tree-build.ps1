# Does one commit build one exe? #80 says a sha pins a working tree, not a commit, and
# it was measured: at dad7a3a a CRLF checkout built index-C3OUB6AM.js (175 894 B) where
# the main tree built index-CJKblEjr.js (175 892 B) - the bundler copies a .svelte
# multi-line literal verbatim, so line endings became the exe's name. `.gitattributes`
# now says `* text=auto eol=lf`, and `verify-artifact.ps1` steps 4c and 4c2 check the
# working copies' line endings and their content against HEAD. That is the *condition*.
# This is the **measurement**: it builds the commit in a tree that did not exist before,
# and says what came out equal and what did not.
#
# How it makes a clean tree: `git archive HEAD` writes blob bytes, so the files on disk
# are the commit's bytes with `.gitattributes` deciding line endings - not whatever the
# operator's editor left behind. Then, in that tree, with this machine's toolchain:
# the frontend build, then `cargo build --release --workspace` with its own
# CARGO_TARGET_DIR so nothing in the main tree's target is read or written.
#
# Four questions, each its own line, each in the three states the house uses
# (`PASS` / `FAIL` / `NOT MEASURED` - a skipped question is not a green line):
#
#   1 is the export the commit's bytes?   every exported file re-hashed as a git blob
#   2 is the recorded build the same commit?  tools\last-build-summary.txt's own tip
#   3 is the embedded UI re-derivable?    frontend asset digest, clean tree vs record
#   4 is the exe byte-identical?         sha256, clean tree vs record; if not, what moved
#
# Exit: 0 every measured question held, 1 a question did not hold, 4 nothing failed but
# at least one question was not measured, 2 it refused to run (dirty tree, another build
# holds the lock, no node_modules to build the UI with).
#
# It deletes what it creates: the export and the target folder go at the start and at
# the end, so the run costs ~1-2 GB only while it runs. -keep leaves them for looking.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools\clean-tree-build.ps1
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools\clean-tree-build.ps1 -keep
param([switch]$keep)
$ErrorActionPreference = 'Continue'
$root = 'C:\Source\TheGoonFlow'
$git = 'C:\Program Files\Git\bin\git.exe'
$npm = Join-Path $env:ProgramFiles 'nodejs\npm.cmd'
$summary = Join-Path $root 'tools\last-build-summary.txt'
$assetRecord = Join-Path $root 'tools\last-build-assets.txt'
$exeShaRecord = Join-Path $root 'tools\last-exe-sha.txt'
$clean = Join-Path $env:TEMP 'goon-clean-tree-build'
$tree = Join-Path $clean 'tree'
$target = Join-Path $clean 'target'
. (Join-Path $root 'tools\asset-digests.ps1')
. (Join-Path $root 'tools\check-report.ps1')

function FirstDiff([string]$a, [string]$b) {
  # How far into the two files do they still agree? A difference at offset 0 is a header,
  # a difference deep in is content - that is the difference between "metadata" and "a
  # different program", and it is cheaper to measure than to guess.
  $fa = [System.IO.File]::OpenRead($a)
  $fb = [System.IO.File]::OpenRead($b)
  try {
    $bufA = New-Object byte[] 65536
    $bufB = New-Object byte[] 65536
    $off = 0
    while ($true) {
      $nA = $fa.Read($bufA, 0, $bufA.Length)
      $nB = $fb.Read($bufB, 0, $bufB.Length)
      $n = [Math]::Min($nA, $nB)
      for ($i = 0; $i -lt $n; $i += 1) {
        if ($bufA[$i] -ne $bufB[$i]) { return ($off + $i) }
      }
      if ($nA -ne $nB) { return ($off + $n) }
      if ($nA -eq 0) { return -1 }
      $off += $n
    }
  }
  finally { $fa.Close(); $fb.Close() }
}

"=== 0. refuse before touching anything ==="
$head = (& $git -C $root rev-parse HEAD)
if (-not $head) { Report 'refuse: HEAD readable' 'fail' 'git rev-parse HEAD printed nothing'; ChecksLine; exit 2 }
$head = "$head".Trim()
"commit = $head"
$dirty = @(& $git -C $root status --porcelain -uall)
if ($dirty.Count -gt 0) {
  Report 'refuse: the tree is the commit' 'fail' "$($dirty.Count) tracked/untracked change(s) - a clean-tree build next to a dirty tree proves nothing about $head. Commit or stash first."
  foreach ($l in @($dirty | Select-Object -First 6)) { "  $l" }
  ChecksLine
  exit 2
}
$lockPath = Join-Path $root 'tools\last-build.lock'
if (Test-Path $lockPath) {
  Report 'refuse: no other release build' 'fail' "$lockPath is held - a release build is running; two of them answer different questions at once"
  ChecksLine
  exit 2
}
$nm = Join-Path $root 'apps\desktop\node_modules'
if (-not (Test-Path $nm)) {
  Report 'refuse: the UI can be built' 'fail' "no node_modules in the main tree - the clean tree gets a junction to it, so `npm run build` needs it to exist"
  ChecksLine
  exit 2
}
Report 'refuse: the tree is the commit' 'pass' "git status clean, no release build holds the lock, node_modules present"
"target dir for this build: $target (removed at the end unless -keep)"

function Wipe {
  # Only ever this script's own folder, and only by exact path - #83 is the lesson about
  # deleting scratch you did not create.
  foreach ($d in @($tree, $target, (Join-Path $clean 'head.zip'))) {
    if (Test-Path $d) {
      try { Remove-Item $d -Recurse -Force -ErrorAction Stop } catch { "  left behind: $d ($($_.Exception.Message))" }
    }
  }
}
Wipe
New-Item -ItemType Directory -Force -Path $clean | Out-Null
New-Item -ItemType Directory -Force -Path $tree | Out-Null

"=== 1. export HEAD, and prove the export is the commit ==="
$zip = Join-Path $clean 'head.zip'
& $git -C $root archive --format=zip -o $zip HEAD 2>&1 | Out-String -Width 200 | ForEach-Object { $_.Trim() }
if (-not (Test-Path $zip)) {
  Report 'clean export is the commit' 'fail' "git archive wrote no $zip"
  ChecksLine
  exit 1
}
Expand-Archive -Path $zip -DestinationPath $tree -Force
Remove-Item $zip -Force -ErrorAction SilentlyContinue

# `git ls-tree -r HEAD` is `<mode> <type> <sha>\t<path>`, stable in every git version.
# Each exported file is re-hashed the way git makes a blob (sha1 over "blob <len>" NUL
# bytes + content), so this proves the bytes on disk are the commit's bytes rather than
# trusting that the export worked.
$entries = @(& $git -C $root ls-tree -r HEAD)
$checked = 0
$bad = @()
foreach ($e in $entries) {
  $tab = $e.IndexOf("`t")
  if ($tab -lt 0) { continue }
  $meta = $e.Substring(0, $tab).Split(' ')
  $blob = $meta[2]
  $rel = $e.Substring($tab + 1)
  $p = Join-Path $tree $rel.Replace('/', '\')
  if (-not (Test-Path -LiteralPath $p)) { $bad += "missing: $rel"; continue }
  $bytes = [System.IO.File]::ReadAllBytes($p)
  $blobHead = [System.Text.Encoding]::ASCII.GetBytes("blob $($bytes.Length)`0")
  # git's blob hash is sha1 over "blob <length>" + NUL + the bytes, so this re-derives
  # what git stored rather than trusting that the export copied the right bytes.
  $buf = New-Object byte[] ($blobHead.Length + $bytes.Length)
  [Array]::Copy($blobHead, 0, $buf, 0, $blobHead.Length)
  [Array]::Copy($bytes, 0, $buf, $blobHead.Length, $bytes.Length)
  $sha1 = [System.Security.Cryptography.SHA1]::Create()
  $hash = ($sha1.ComputeHash($buf) | ForEach-Object { $_.ToString('x2') }) -join ''
  if ($hash -ne $blob) { $bad += "differs from its blob: $rel ($hash)" }
  $checked += 1
}
if ($bad.Count -eq 0 -and $checked -eq $entries.Count) {
  Report 'clean export is the commit' 'pass' "$checked tracked file(s) re-hashed against their blob objects, none differs"
}
else {
  Report 'clean export is the commit' 'fail' "$($bad.Count) of $($entries.Count) file(s) do not match their blob - the clean tree is not the commit"
  foreach ($l in @($bad | Select-Object -First 6)) { "  $l" }
  ChecksLine
  exit 1
}

# The UI's tools are not source. node_modules is a build dependency the repo does not
# carry, so the clean tree gets a junction to the main tree's copy rather than a copy:
# the source bytes still come only from the commit, and what the compiler does with them
# still depends on the toolchain, which is stated rather than hidden.
New-Item -ItemType Junction -Path (Join-Path $tree 'apps\desktop\node_modules') -Target $nm | Out-Null

"=== 2. the build, in that tree ==="
& (Join-Path $root 'tools\dev-env.ps1')
$feExit = 'no npm'
$cleanDigest = 'none'
$cleanAssetCount = 0
$dist = Join-Path $tree 'apps\desktop\dist'
if (Test-Path $npm) {
  Push-Location (Join-Path $tree 'apps\desktop')
  & $npm run build 2>&1 | Out-File -Encoding utf8 (Join-Path $clean 'frontend-build.log')
  $feExit = $LASTEXITCODE
  Pop-Location
  if ($feExit -eq 0 -and (Test-Path $dist)) {
    $lines = Get-AssetLines -Dist $dist
    $cleanAssetCount = $lines.Count
    $cleanDigest = Get-AssetDigest -Lines $lines
  }
}
"frontend build exit=$feExit assets=$cleanAssetCount digest=$cleanDigest"
if ($feExit -ne 0) {
  Report 'clean tree builds its UI' 'fail' "npm run build exit=$feExit, log: $(Join-Path $clean 'frontend-build.log')"
  ChecksLine
  exit 1
}
Report 'clean tree builds its UI' 'pass' "$cleanAssetCount asset(s), digest $cleanDigest"

$log = Join-Path $clean 'build.log'
$env:CARGO_TARGET_DIR = $target
Push-Location $tree
cargo build --release --workspace --message-format short 2>&1 | Out-File -Encoding utf8 $log
$cargoExit = $LASTEXITCODE
Pop-Location
$linesOut = @(Get-Content $log -ErrorAction SilentlyContinue)
$finished = @($linesOut | Select-String -Pattern 'Finished `release` profile').Count
if ($cargoExit -eq 0 -and $finished -gt 0) {
  Report 'clean tree builds the exe' 'pass' "cargo exit=0, log $(if ($linesOut) { $linesOut.Count } else { 0 }) line(s)"
}
else {
  Report 'clean tree builds the exe' 'fail' "cargo exit=$cargoExit, 'Finished' lines=$finished, log: $log"
  foreach ($l in @($linesOut | Select-String -Pattern '^error' | Select-Object -First 6)) { "  $($l.Line)" }
  ChecksLine
  exit 1
}
$cleanExe = Join-Path $target 'release\GoonFlow.exe'
if (-not (Test-Path $cleanExe)) {
  Report 'clean tree builds the exe' 'fail' "no exe at $cleanExe"
  ChecksLine
  exit 1
}
$cleanSha = (Get-FileHash $cleanExe -Algorithm SHA256).Hash.ToUpper()
$cleanItem = Get-Item $cleanExe
"clean exe: $($cleanItem.Length) bytes sha256 $cleanSha"

"=== 3. the same questions, asked of the recorded in-tree build ==="
$recTip = ''
if (Test-Path $summary) {
  $m = Select-String -Path $summary -Pattern '^git tip at build: ([0-9a-f]{7,40})' | Select-Object -First 1
  if ($m) { $recTip = $m.Matches[0].Groups[1].Value }
}
if ($recTip -eq '') {
  Report 'the recorded build names its commit' 'not-measured' "last-build-summary.txt has no 'git tip at build' line - run tools\run-release.ps1 with the #80 record so a tip is written"
  Report 'embedded UI is re-derivable from the commit' 'not-measured' 'the pair is not a pair: the recorded build does not say which commit it came from'
  Report 'the exe is re-derivable from the commit' 'not-measured' 'the pair is not a pair: the recorded build does not say which commit it came from'
  ChecksLine
  $code = ChecksExit
  if (-not $keep) { Wipe }
  exit $code
}
if ($recTip -ne $head) {
  Report 'the recorded build names its commit' 'fail' "the record says $recTip, this export is $head - run tools\run-release.ps1 at $head before comparing"
  Report 'embedded UI is re-derivable from the commit' 'not-measured' 'the two builds are of different commits'
  Report 'the exe is re-derivable from the commit' 'not-measured' 'the two builds are of different commits'
  ChecksLine
  $code = ChecksExit
  if (-not $keep) { Wipe }
  exit $code
}
Report 'the recorded build names its commit' 'pass' "record and export are both $head"

$recDigest = 'none'
if (Test-Path $assetRecord) {
  $m = Select-String -Path $summary -Pattern '^frontend digest: ([0-9A-Fa-f]{64})' | Select-Object -First 1
  if ($m) { $recDigest = $m.Matches[0].Groups[1].Value.ToUpper() }
  $recCount = (Read-AssetRecord -Path $assetRecord).Count
  "recorded frontend: $recDigest ($recCount assets), clean tree: $cleanDigest ($cleanAssetCount assets)"
  if ($recDigest -eq 'none') {
    Report 'embedded UI is re-derivable from the commit' 'not-measured' 'the record holds no frontend digest'
  }
  elseif ($recDigest -eq $cleanDigest) {
    Report 'embedded UI is re-derivable from the commit' 'pass' "the commit alone gives the UI this exe embeds ($recCount assets)"
  }
  else {
    Report 'embedded UI is re-derivable from the commit' 'fail' "the same commit built a different UI - the drift #80 measured is still here"
  }
}
else {
  Report 'embedded UI is re-derivable from the commit' 'not-measured' "no $assetRecord"
}

$inExe = Join-Path $root 'target\release\GoonFlow.exe'
$recSha = 'none'
if (Test-Path $exeShaRecord) { $recSha = (Get-Content $exeShaRecord -Raw).Trim().ToUpper() }
if (-not (Test-Path $inExe)) {
  Report 'the exe is re-derivable from the commit' 'not-measured' "no in-tree exe at $inExe to compare against"
}
elseif ($recSha -ne (Get-FileHash $inExe -Algorithm SHA256).Hash.ToUpper()) {
  Report 'the exe is re-derivable from the commit' 'not-measured' "the in-tree exe on disk is not the recorded build ($recSha) - run tools\run-release.ps1 first, otherwise the pair is a stale binary"
}
else {
  $inItem = Get-Item $inExe
  "in-tree exe: $($inItem.Length) bytes sha256 $recSha"
  if ($recSha -eq $cleanSha) {
    Report 'the exe is re-derivable from the commit' 'pass' "one commit, one exe: $recSha from two different folders"
  }
  else {
    $off = FirstDiff $inExe $cleanExe
    Report 'the exe is re-derivable from the commit' 'fail' "the same commit built two exes: in-tree $($inItem.Length) B vs clean $($cleanItem.Length) B, first difference at offset $off - the folder the build ran in is part of the answer, so a sha names commit + folder, not commit alone"
  }
}

""
ChecksLine
$code = ChecksExit
if (-not $keep) { Wipe }
if ($code -eq 1) { "VERDICT: FAILED - a measured question did not hold"; exit 1 }
if ($code -eq 4) { "VERDICT: NOT FULLY MEASURED - a question did not run; do not quote this as a sign-off"; exit 4 }
"VERDICT: the clean checkout of $head reproduces the recorded build"
exit 0

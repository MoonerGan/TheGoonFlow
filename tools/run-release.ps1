# one-shot: dev env + release build, log to tools\last-build-output.log.
# Stops a running GoonFlow first (cargo cannot replace a live exe), then writes
# tools\last-build-summary.txt with the exe's mtime, size and sha256 so a report
# can say exactly which bytes were tested. Verify with tools\verify-artifact.ps1.
#
# Why the ceremony below exists: a tagged run once printed "exit=0 sha=..." for a
# build that never happened. The build log was still held by another release run,
# Out-File threw, cargo never started, and $LASTEXITCODE/Get-FileHash happily
# reported the *previous* build's numbers. A summary line that cannot be trusted
# is worse than no summary, so every step that could fake a success is checked.
#
# Step 0 exists for the same reason: `cargo build --release` never runs tauri's
# beforeBuildCommand, so the UI that gets embedded is whatever apps\desktop\dist
# happens to hold. Two artifacts were shipped whose windows loaded
# http://localhost:1420 instead (see invariant 23 in docs/DEVELOPMENT.md), so the
# frontend is built here, the dist directory is touched so cargo re-embeds it, and
# tools\webview-embedded-test.ps1 (verify-artifact step 0) proves the result.
# Usage: powershell -ExecutionPolicy Bypass -File tools\run-release.ps1 -tag m11
param([string]$tag = 'dev')
$ErrorActionPreference = 'Continue'
& "$PSScriptRoot\dev-env.ps1"
. "$PSScriptRoot\asset-digests.ps1"
Set-Location "$PSScriptRoot\.."
$log = "$PSScriptRoot\last-build-output.log"
$exe = "$PSScriptRoot\..\target\release\GoonFlow.exe"

# One release build at a time: two of them fight over target AND over this log,
# and the loser writes numbers describing someone else's exe.
$lockPath = "$PSScriptRoot\last-build.lock"
try {
    $lock = [System.IO.File]::Open($lockPath, 'CreateNew', 'Write', 'None')
} catch {
    Write-Output "ABORT: another release build holds $lockPath"
    Write-Output "       (remove that file only once you are sure no build is running)"
    exit 2
}
try {
    # Take the log now, so a locked log fails BEFORE cargo is invoked rather than
    # swallowing the build output.
    $probe = [System.IO.File]::Open($log, 'Create', 'Write', 'None')
    $probe.Close()
} catch {
    $lock.Close()
    Remove-Item $lockPath -Force -ErrorAction SilentlyContinue
    Write-Output "ABORT: cannot open $log for writing: $($_.Exception.Message)"
    exit 2
}

try {
    # The lint gate (#129). docs\DEVELOPMENT.md:2198-2201 says clippy must report 0 warnings, and
    # this path built a release without ever running it, so the rule lived only in prose. It runs
    # first, before the frontend: a lint failure then costs the lint pass and nothing else. The
    # toolchain identity is recorded with the exit, because "clippy said 0 warnings" only means
    # something once you know which clippy was asked.
    $lintLog = "$PSScriptRoot\last-release-lint.log"
    $lintStart = Get-Date
    # Redirected through cmd, not through a PowerShell pipeline. Merging stderr into the pipeline
    # decorates the lines ("cargo :    Compiling goonflow-desktop v0.1.0 …"), and every count below
    # is anchored at '^' - measured at the m129 release run, the crate was checked and the summary
    # printed "0 crates checked". Raw bytes in, honest counts out.
    cmd /c "cargo clippy --workspace --all-targets -- -D warnings > `"$lintLog`" 2>&1"
    $lintExit = $LASTEXITCODE
    $lintSeconds = [int]((Get-Date) - $lintStart).TotalSeconds
    $lintLines = @(Get-Content $lintLog -ErrorAction SilentlyContinue)
    # No BOM through this redirection, but a '^' match on line 1 is too easy to defeat silently, so
    # the strip stays (#117 hit the same thing reading a test log written by Out-File).
    if ($lintLines.Count -gt 0) { $lintLines[0] = $lintLines[0] -replace "^\uFEFF", '' }
    $lintErr = @($lintLines | Select-String -Pattern '^error').Count
    $lintWarn = @($lintLines | Select-String -Pattern '^warning').Count
    # A warm clippy cache answers "0 warnings" in about a second without compiling this crate, which
    # is an answer about someone else's run. Counting the crates this pass actually checked is what
    # makes the summary line mean what it says (docs\DEVELOPMENT.md:2199-2201).
    $lintChecked = @($lintLines | Select-String -Pattern '^\s*(Compiling|Checking) ').Count
    $rustcId = (@(& rustc -vV 2>&1) | Where-Object { $_ -like 'rustc *' } | Select-Object -First 1)
    $clippyId = (@(& cargo clippy --version 2>&1) | Where-Object { $_ -like 'clippy*' } | Select-Object -First 1)
    if ($lintExit -ne 0) {
        Write-Output "ABORT: clippy exit=$lintExit with $lintErr error lines and $lintWarn warning lines in $($lintLines.Count) log lines, log: $lintLog"
        Write-Output "       toolchain: $rustcId / $clippyId"
        if ($lintLines.Count -eq 0) {
            Write-Output "       the log is empty, so cargo never answered: this is not a lint result"
        }
        if (Test-Path $lintLog) { Get-Content $lintLog -Tail 20 | Out-String -Width 200 }
        exit 1
    }

    # 0. the UI that will be embedded. A stale dist makes an exe that starts, answers
    # the companion API, reacts to the panic key - and shows a screen that has nothing
    # to do with the commit it is labelled with. So build it, and fail rather than
    # build around an old one.
    $root = (Get-Location).Path

    # #80: a sha has to be attributable to a commit, so the record names one. It used to
    # hold only a digest and a timestamp, which meant "this exe is d78c51a" could never be
    # checked afterwards. `git status` clean is NOT the condition - measured at dad7a3a,
    # 31 of 120 tracked files had a working copy that was not their blob while status
    # stayed clean - so the count of files that disagree with their blob is recorded too.
    $git = 'C:\Program Files\Git\bin\git.exe'
    $tip = "$(& $git -C $root rev-parse HEAD)".Trim()
    if (-not $tip) { $tip = 'unknown' }
    $stat = @(& $git -C $root status --porcelain -uall)
    # Two different questions, and each line has to say which one it answered. `ls-files --eol`
    # reads **line endings** only (the dad7a3a finding: working copies with CRLF that `git
    # status` hid); it never looks at content. Measured at m103: this record printed
    # "tracked files whose working copy is not their blob: 0" while `git status` listed 6
    # changed files, because content was never the thing being counted. So the content
    # difference against HEAD is measured on its own line, and neither line claims the other.
    $notBlob = @(@(& $git -C $root ls-files --eol) | Where-Object { $_ -match ' w/(crlf|mixed)' })
    $notHead = @(& $git -C $root diff --name-only HEAD)
    $eolNote = 'this counts line endings only, never content - the #80 finding'
    if ($notHead.Count -eq 0) {
        $headNote = "0 - so the sha above can name commit $tip, not only this folder"
    } else {
        $headNote = "$($notHead.Count) - so the sha above names this folder, not commit $tip ($($notHead -join ', '))"
    }

    $dist = Join-Path $root 'apps\desktop\dist'
    $npm = Join-Path $env:ProgramFiles 'nodejs\npm.cmd'
    $feLog = "$PSScriptRoot\last-frontend-build.log"
    $feExit = 'no npm'
    $feFiles = @()
    $assetLines = @()
    $assetDigest = 'none'
    $assetCount = 0
    if (Test-Path $npm) {
        Push-Location (Join-Path $root 'apps\desktop')
        & $npm run build 2>&1 | Out-File -Encoding utf8 $feLog
        $feExit = $LASTEXITCODE
        Pop-Location
        if ($feExit -eq 0 -and (Test-Path $dist)) {
            # #80 step 3: a digest per embedded asset, not just name and length. Two
            # builds of the same commit were measured producing index-CJKblEjr.js
            # (175 892 B) and index-C3OUB6AM.js (175 894 B) - the hash-named bundle is
            # the UI the exe embeds, and "name + length" cannot say which one went in.
            # The record is tools\last-build-assets.txt (`path bytes sha256`, LF,
            # gitignored); verify-artifact step 4 re-derives it from the tree.
            $assetLines = Get-AssetLines -Dist $dist
            $assetCount = $assetLines.Count
            $assetDigest = Get-AssetDigest -Lines $assetLines
            if ($assetCount -gt 0) {
                Write-AssetRecord -Lines $assetLines -Path (Join-Path $PSScriptRoot 'last-build-assets.txt')
            }
            $feFiles = @(Get-ChildItem $dist -Recurse -File | ForEach-Object { $_.Name + ' ' + $_.Length })
            # tauri-build only watches the dist directory itself
            # (tauri-build-2.7.4 codegen/context.rs:96), so bump it: otherwise cargo
            # reuses yesterday's embedded assets without noticing.
            (Get-Item $dist).LastWriteTime = Get-Date
        }
    }
    if ($feExit -ne 0) {
        Write-Output "ABORT: frontend build failed (exit=$feExit), log: $feLog"
        if (Test-Path $feLog) { Get-Content $feLog -Tail 20 | Out-String -Width 200 }
        exit 1
    }

    $pre = $null
    if (Test-Path $exe) {
        $preItem = Get-Item $exe
        $pre = "$($preItem.LastWriteTime.ToString('s'))/$($preItem.Length)"
    }

    $running = @(Get-Process GoonFlow -ErrorAction SilentlyContinue)
    if ($running.Count) {
        Write-Output "stopping running GoonFlow (PID $($running.Id -join ','))"
        $running | ForEach-Object { $_.Kill() }
        Start-Sleep -Seconds 2
    }

    cargo build --release --workspace --message-format short 2>&1 | Out-File -Encoding utf8 $log
    $exit = $LASTEXITCODE

    $lines = @(Get-Content $log -ErrorAction SilentlyContinue)
    # cargo always ends with "Finished `release` profile"; no such line means the
    # build did not run to completion, so nothing below may be reported as new.
    $finished = @($lines | Select-String -Pattern 'Finished `release` profile').Count
    $buildRan = ($lines.Count -gt 0) -and ($finished -gt 0)

    if (Test-Path $exe) {
        $sha = (Get-FileHash $exe -Algorithm SHA256).Hash
        $item = Get-Item $exe
        $sha | Set-Content -Encoding utf8 "$PSScriptRoot\last-exe-sha.txt"
    } else {
        $sha = 'MISSING'; $item = $null
    }
    $post = if ($item) { "$($item.LastWriteTime.ToString('s'))/$($item.Length)" } else { 'none' }

    @(
        "tag: $tag"
        "clippy --workspace --all-targets -- -D warnings: exit=$lintExit in ${lintSeconds}s, $lintErr error lines, $lintWarn warning lines, $lintChecked crates checked (0 means a warm cache answered, not this code compiled) -> $lintLog"
        "toolchain that answered: $rustcId / $clippyId; rust-toolchain.toml present: $(if (Test-Path (Join-Path (Get-Location) 'rust-toolchain.toml')) { 'yes - ' + ((Get-Content (Join-Path (Get-Location) 'rust-toolchain.toml') | Where-Object { $_ -like 'channel *' }) -join '') } else { 'no' })"
        "frontend build exit: $feExit"
        "embedded frontend: $($feFiles -join ' | ')"
        "frontend assets recorded: $assetCount (path bytes sha256) -> tools\last-build-assets.txt"
        "frontend digest: $assetDigest (sha256 over those asset lines, LF, no BOM)"
        "cargo build --release exit: $exit"
        "build ran to completion: $(if ($buildRan) { 'yes' } else { 'NO - the numbers below are the previous build' })"
        "log lines: $($lines.Count)"
        "exe: $exe"
        "exe before: $($pre)"
        "exe after:  $($post)"
        "exe rebuilt: $(if ($pre -and $post -ne $pre) { 'yes' } elseif ($pre) { 'no (cargo had nothing to do)' } else { 'new' })"
        "exe mtime: $($item.LastWriteTime)"
        "exe bytes: $($item.Length)"
        "exe sha256: $sha"
        "git tip at build: $tip"
        "git status clean at build: $(if ($stat.Count -eq 0) { 'yes' } else { "NO - $($stat.Count) change(s)" })"
        "tracked files whose working copy has non-LF line endings: $($notBlob.Count) ($eolNote)"
        "tracked files whose content differs from HEAD: $headNote"
        "errors: $(@($lines | Select-String -Pattern '^error|^error\[').Count)"
        "warnings: $(@($lines | Select-String -Pattern '^warning:').Count)"
        "built-at: $(Get-Date -Format 's')"
    ) | Set-Content -Encoding utf8 "$PSScriptRoot\last-build-summary.txt"

    Write-Output "exit=$exit buildRan=$buildRan feExit=$feExit sha=$sha"
    if (-not $buildRan) { exit 3 }
} finally {
    $lock.Close()
    Remove-Item $lockPath -Force -ErrorAction SilentlyContinue
}

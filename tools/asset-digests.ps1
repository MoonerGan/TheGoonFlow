# Shared frontend-asset digests (#80 step 3), dot-sourced by run-release.ps1 (which
# writes the record) and verify-artifact.ps1 (which re-derives it). One implementation
# on purpose: two copies of "how the embedded UI is digested" would eventually disagree,
# and then a comparison between them would compare nothing.
#
# Why this exists at all: two builds of the *same commit* were measured producing
# index-CJKblEjr.js (175 892 B) and index-C3OUB6AM.js (175 894 B) - the hash-named
# bundle is what the exe embeds, and a summary of "name + length" cannot tell you which
# one went in. A sha has to pin a commit, so every embedded asset gets its own digest.
#
# The format is one asset per line: `<relative/path> <bytes> <SHA256-upper>`, sorted by
# path, LF, no BOM. The aggregate digest is sha256 over exactly those bytes, so a report
# can quote one string for "the UI this build embedded".
#
# What a comparison can honestly claim: the working tree's `apps/desktop/dist` still
# hashes to the record. What it cannot claim: what bytes are inside the exe - nothing
# here opens the binary, and a verifier must not say more than it measured.

function Get-AssetLines {
  param([Parameter(Mandatory = $true)][string]$Dist)
  $lines = @()
  if (-not (Test-Path $Dist)) { return ,$lines }
  $root = (Resolve-Path $Dist).Path
  foreach ($f in @(Get-ChildItem $root -Recurse -File | Sort-Object FullName)) {
    $rel = $f.FullName.Substring($root.Length).TrimStart('\', '/').Replace('\', '/')
    $lines += "$rel $($f.Length) $((Get-FileHash $f.FullName -Algorithm SHA256).Hash.ToUpper())"
  }
  return ,$lines
}

function Get-AssetText {
  param([Parameter(Mandatory = $true)][AllowEmptyCollection()][array]$Lines)
  if ($Lines.Count -eq 0) { return '' }
  return (($Lines -join "`n") + "`n")
}

# sha256 over the asset text. Written to a temp file rather than hashed in memory
# because Get-FileHash is the house's digest primitive and its byte handling is what
# every other digest in this repo was produced by.
function Get-AssetDigest {
  param([Parameter(Mandatory = $true)][AllowEmptyCollection()][array]$Lines)
  if ($Lines.Count -eq 0) { return 'none' }
  $tmp = Join-Path $env:TEMP 'goon-frontend-digest.txt'
  [System.IO.File]::WriteAllText($tmp, (Get-AssetText $Lines), (New-Object System.Text.UTF8Encoding($false)))
  $dig = (Get-FileHash $tmp -Algorithm SHA256).Hash.ToUpper()
  Remove-Item $tmp -Force -ErrorAction SilentlyContinue
  return $dig
}

function Write-AssetRecord {
  param(
    [Parameter(Mandatory = $true)][AllowEmptyCollection()][array]$Lines,
    [Parameter(Mandatory = $true)][string]$Path
  )
  # Set-Content would write CRLF and add a BOM on Windows PowerShell, and this record is
  # compared byte for byte afterwards - so it is written exactly as LF, no BOM.
  [System.IO.File]::WriteAllText($Path, (Get-AssetText $Lines), (New-Object System.Text.UTF8Encoding($false)))
}

function Read-AssetRecord {
  param([Parameter(Mandatory = $true)][string]$Path)
  if (-not (Test-Path $Path)) { return $null }
  $text = [System.IO.File]::ReadAllText($Path, [System.Text.Encoding]::UTF8)
  return @((($text -replace "`r`n", "`n") -split "`n") | Where-Object { $_.Trim() -ne '' })
}

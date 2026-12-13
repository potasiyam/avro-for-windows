# CI log gate (issue #66, criterion 1): NO typed user content in logs.
#
# Scans production source under crates/*/src (test modules are skipped by
# brace tracking) and fails on:
#   1. ANY println!/eprintln!/print!/dbg! outside a test module — production
#      logging must go through the two audited sinks only.
#   2. ANY `alog!`/`probe(` call whose FORMAT STRING is not in
#      tools/log-allowlist.txt. The allowlist IS the audit: every entry was
#      hand-checked (release gate #66) to carry only counts, HRESULT/HR
#      codes, µs/ms timings, paths, VK/HKL/flag/GUID values and static
#      labels — never search queries, composition text, or candidate text.
#      A new log line must add its format string here (reviewable diff) or
#      CI fails.
#
# Usage:
#   pwsh -File tools/log-gate.ps1            # gate (CI + local)
#   pwsh -File tools/log-gate.ps1 -Update    # regenerate the allowlist from
#                                            # current sources (then REVIEW it)
#   pwsh -File tools/log-gate.ps1 -Repo <dir>  # gate another tree (fixtures;
#                                            # tools/log-gate-selftest.ps1)
# Every double-quoted literal in a log call is audited (issue #46), so branch
# strings like the else arm of `probe(if ok { "A" } else { "B" })` must be
# allowlisted too.
param([switch]$Update, [string]$Repo)

$ErrorActionPreference = 'Stop'
$repo = if ($Repo) { $Repo } else { Split-Path -Parent $PSScriptRoot }
$allowFile = Join-Path $repo 'tools/log-allowlist.txt'
if (-not (Test-Path $allowFile) -and -not $Update) {
  Write-Host "log-gate: allowlist missing: $allowFile - refusing to pass."
  exit 1
}

function Get-ProductionLines([string]$path) {
  # Return (line numbers, text) of all lines OUTSIDE `#[cfg(test)] mod …{ }`
  # regions. Brace counting is naive but safe here: string literals in this
  # codebase carry only BALANCED braces (format placeholders), so depth math
  # is unaffected.
  $lines = [System.IO.File]::ReadAllLines($path)
  $out = @()
  $depth = 0
  $dropUntilDepth = -1   # depth value at which the test module ends
  $pendingTest = $false
  for ($i = 0; $i -lt $lines.Count; $i++) {
    $t = $lines[$i]
    if ($dropUntilDepth -ge 0) {
      $depth += ([regex]::Matches($t, '\{').Count) - ([regex]::Matches($t, '\}').Count)
      if ($depth -le $dropUntilDepth) { $dropUntilDepth = -1 }
      continue
    }
    if ($t -match '^\s*#\s*\[cfg\(test\)\]\s*$') { $pendingTest = $true; continue }
    if ($pendingTest -and $t -match '^\s*(pub(\([^)]*\))?\s+)?mod\s+\w+') {
      # Carry the opener's brace into the region depth; the drop ends when
      # depth falls back BELOW the opener level.
      $depth += ([regex]::Matches($t, '\{').Count) - ([regex]::Matches($t, '\}').Count)
      if ($depth -gt 0) { $dropUntilDepth = $depth - 1 }
      $pendingTest = $false
      continue
    }
    if ($pendingTest) { $pendingTest = $false }  # cfg(test) on a lone item: keep scanning (its #[test] fns still carry test noise; handled below)
    $out += [pscustomobject]@{ N = $i + 1; Text = $t }
  }
  return ,$out
}

function Join-Call([object[]]$prod, [int]$startIdx) {
  # From the line at $startIdx (contains the macro/fn call open paren), join
  # lines until parens balance; return the joined text.
  $text = ''
  $open = 0; $close = 0
  for ($j = $startIdx; $j -lt $prod.Count; $j++) {
    $text += ' ' + $prod[$j].Text
    $open += ([regex]::Matches($prod[$j].Text, '\(').Count)
    $close += ([regex]::Matches($prod[$j].Text, '\)').Count)
    if ($open -gt 0 -and $open -eq $close) { break }
  }
  return $text
}

function Get-FormatStrings([string]$callText) {
  # EVERY double-quoted string literal in the call (handles \" escapes).
  # Issue #46: auditing only the first one hides branch strings such as the
  # else arm of `probe(if ok { "A" } else { "B" })`.
  $out = @()
  foreach ($m in [regex]::Matches($callText, '"((?:[^"\\]|\\.)*)"')) {
    $out += $m.Groups[1].Value
  }
  return ,$out
}

$violations = @()
$found = New-Object System.Collections.Generic.SortedSet[string]

$srcFiles = Get-ChildItem (Join-Path $repo 'crates') -Recurse -Filter *.rs |
  Where-Object { $_.FullName -match '[/\\]src[/\\]' }
# Fail CLOSED: a scan that sees zero files proves nothing, and the filter
# above once matched zero files on Linux (backslash-only regex vs the
# forward-slash FullName Get-ChildItem returns there) — the gate passed
# vacuously. Empty scan = broken gate, not a clean repo.
if ($srcFiles.Count -eq 0) {
  Write-Host 'log-gate: scanned 0 files - the source filter is broken on this platform; refusing to pass.'
  exit 1
}

# Allowlist entries, normalized once. .NET ReadAllLines = UTF-8 by default
# (PS 5.1 Get-Content reads BOM-less UTF-8 as ANSI and the µs entries would
# never match). Entry normalization: strip comments, surrounding whitespace
# AND wrapping double quotes - hand-added entries (the documented workflow)
# sometimes carry the source-side quoting (a3d547a did), and a quoted entry
# can never equal the extracted format string, failing the gate on strings
# that ARE audited.
$allowEntries = New-Object 'System.Collections.Generic.HashSet[string]'
if (Test-Path $allowFile) {
  foreach ($line in [System.IO.File]::ReadAllLines($allowFile)) {
    $entry = ($line -replace '^###\s*', '').Trim()
    $entry = $entry -replace '^"', '' -replace '"$', ''
    if ($entry) { [void]$allowEntries.Add($entry) }
  }
}

foreach ($file in $srcFiles) {
  $prod = Get-ProductionLines $file.FullName
  $rel = $file.FullName.Substring($repo.Length + 1)
  for ($i = 0; $i -lt $prod.Count; $i++) {
    $t = $prod[$i].Text
    # Comments never count (a doc comment like "MSAA caret probe (cascade"
    # must not be mistaken for a call site).
    if ($t -match '^\s*//') { continue }
    # Rule 1: no direct console/debug printers in production code.
    if ($t -match '\b(println!|eprintln!|print!|eprint!|dbg!)') {
      $violations += "${rel}:$($prod[$i].N): direct printer in production code: $($t.Trim())"
      continue
    }
    # Rule 2: every alog!/probe( call's format string must be allowlisted.
    # (?<!fn ) skips the sink definitions; the word-char lookbehind skips
    # identifiers like fresh_probe(.
    if ($t -match '(?:crate::)?(alog!|(?<![A-Za-z0-9_])(?<!fn )probe)\s*\(') {
      $call = Join-Call $prod $i
      $fmts = Get-FormatStrings $call
      if ($fmts.Count -eq 0) {
        $violations += "${rel}:$($prod[$i].N): log call without a literal format string (cannot verify zero-user-content): $($t.Trim())"
      } else {
        foreach ($fmt in $fmts) {
          [void]$found.Add($fmt)
          if (-not $Update -and -not $allowEntries.Contains($fmt)) {
            $violations += "${rel}:$($prod[$i].N): format string not in tools/log-allowlist.txt (add it ONLY if it carries zero user content): `"$fmt`""
          }
        }
      }
    }
  }
}

if ($Update) {
  $header = @(
    '# Allowlisted log format strings (issue #66, criterion 1) - lines starting',
    '# with ### are comments. The CI log-gate (tools/log-gate.ps1) fails on any',
    '# alog!/probe( format string NOT listed here. Every entry was hand-audited',
    '# to carry only counts, HRESULT codes, timings, paths, VK/HKL/flag values',
    '# and static labels - NEVER search queries, composition, or candidate text.',
    '# Regenerate with -Update, but REVIEW the diff: the gate is only as good',
    '# as the audit behind this file.'
  )
  # BOM-less UTF-8 via .NET (PS 5.1 Set-Content -Encoding utf8 adds a BOM and
  # mangles non-ASCII that arrived through the no-BOM script literal layer).
  [System.IO.File]::WriteAllLines($allowFile, ($header + @($found)),
    (New-Object System.Text.UTF8Encoding($false)))
  Write-Host "allowlist written: $($found.Count) format strings -> $allowFile"
  Write-Host 'REVIEW tools/log-allowlist.txt before committing.'
  exit 0
}

Write-Host ("log-gate: scanned {0} files, {1} allowlisted format strings, {2} violation(s)" -f $srcFiles.Count, $found.Count, $violations.Count)
if ($violations.Count -gt 0) {
  $violations | ForEach-Object { Write-Host "VIOLATION $_" }
  exit 1
}
Write-Host 'PASS: zero user-content paths in production logging.'
exit 0

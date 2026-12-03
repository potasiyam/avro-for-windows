# Fail when any AGENTS.md chain exceeds the repo project-doc cap
# (18,432 bytes = root 12,288 + parser 6,144). The cap governs the COMBINED
# chain from the repo root to the working directory (root + every AGENTS.md
# between), not the root file alone - the #103 review measured the
# crates/parser chain 518 bytes over the old 32,768 Codex default while the
# root file fit. PR3 tightened the cap and compressed the files to fit.
# .gitattributes makes every checkout LF (*.md eol=lf), so on-disk byte
# counts equal blob sizes. #99 showed a silent truncation cut 22 of 35
# Gotchas bullets; #100/#108 landed the files under the old cap - this gate
# keeps every chain under the new one. Pass -Cap to assert a different limit;
# -Warn N prints TIGHT (exit 0) when a chain has < N bytes of headroom.
# Note: .codex/config.toml (#101) raises Codex's default to 65,536 for
# TRUSTED clones only; this guard holds the tighter repo cap because
# untrusted clones ignore that file entirely.
param([int]$Cap = 18432, [int]$Warn = 512)
$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$files = @(& git -C $repo ls-files -- AGENTS.md '*AGENTS.md' |
  Where-Object { $_ } | Sort-Object -Unique)
if ($files.Count -eq 0) { Write-Error 'no tracked AGENTS.md files found'; exit 1 }
$size = @{}
foreach ($f in $files) {
  $p = Join-Path $repo ($f -replace '/', [IO.Path]::DirectorySeparatorChar)
  $size[$f] = (Get-Item $p).Length
}
$fail = 0
# Per-file budgets from #128 PR3 (the chain cap alone would let a single
# oversized root file hide behind short crate files).
$budgets = @{ 'AGENTS.md' = 12288; 'crates/parser/AGENTS.md' = 6144; 'crates/tsf/AGENTS.md' = 5120 }
foreach ($entry in $budgets.GetEnumerator()) {
  if (-not $size.ContainsKey($entry.Key)) { continue }
  $actual = $size[$entry.Key]
  if ($actual -gt $entry.Value) {
    Write-Host ("OVER  {0,6} / {1} B  {2} (per-file budget)" -f $actual, $entry.Value, $entry.Key)
    $fail = 1
  }
}
foreach ($f in $files) {
  # walk the path root->file, collecting every AGENTS.md a session rooted at
  # $f's directory would load (root file first, then each directory level)
  $parts = $f -split '/'
  $chain = @()
  for ($i = -1; $i -lt $parts.Count - 1; $i++) {
    $cand = if ($i -lt 0) { 'AGENTS.md' }
            else { (($parts[0..$i] -join '/') + '/AGENTS.md') }
    if ($size.ContainsKey($cand)) { $chain += $cand }
  }
  $total = ($chain | ForEach-Object { $size[$_] } | Measure-Object -Sum).Sum
  $label = $chain -join ' + '
  if ($total -le $Cap) {
    $headroom = $Cap - $total
    if ($Warn -gt 0 -and $headroom -lt $Warn) {
      Write-Host ("TIGHT {0,6} / {1} B  ({2} B headroom)  {3}" -f $total, $Cap, $headroom, $label)
    } else {
      Write-Host ("OK    {0,6} / {1} B  {2}" -f $total, $Cap, $label)
    }
  } else {
    Write-Host ("OVER  {0,6} / {1} B  {2}  <- shrink the deepest file" -f $total, $Cap, $label)
    $fail = 1
  }
}
if ($fail) {
  Write-Host "A chain (or file) is over the repo doc cap - a capped reader would lose content."
  exit 1
}
exit 0

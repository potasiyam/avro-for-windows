# Assert the #128 directive ledger: normative atoms survive the PR3 rewrite,
# and the stale pre-#132 packaging claims stay gone. PS 5.1, ASCII only.
# Fails closed on a missing AGENTS.md so a moved/renamed file cannot pass.
# Stale-claim scan covers the docs where those claims originally lived
# (AGENTS.md + README.md + PROJECT-STATUS.md), not just the rule files.
$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$agents = @('AGENTS.md', 'crates/parser/AGENTS.md', 'crates/tsf/AGENTS.md',
            'crates/installer/AGENTS.md', 'tools/AGENTS.md', '.github/AGENTS.md')
$staleFiles = $agents + @('README.md', 'PROJECT-STATUS.md')
$missing = @()
$all = ''
foreach ($f in $agents) {
  $p = Join-Path $repo ($f -replace '/', [IO.Path]::DirectorySeparatorChar)
  if (-not (Test-Path -LiteralPath $p)) { $missing += $f; continue }
  $all += [System.IO.File]::ReadAllText($p) + "`n"
}
if ($missing.Count -gt 0) {
  $missing | ForEach-Object { Write-Host "BAD missing AGENTS file: $_" }
  exit 1
}

$violations = @()
foreach ($token in @('NextTEx', 'PipeToDot', 'Bisharga', 'EnableJoNukta',
    'require_real_lm', 'autodict.dct', 'TF_ES_ASYNC', 'ALL APPLICATION PACKAGES',
    'InstallLayoutOrTip', 'SettingsVersion', 'Ctrl+F12', '6.0.2',
    'Start-Process', 'ProductCode', 'do-not-argue')) {
  if (-not $all.Contains($token)) { $violations += "directive atom lost: $token" }
}
foreach ($f in $staleFiles) {
  $p = Join-Path $repo ($f -replace '/', [IO.Path]::DirectorySeparatorChar)
  if (-not (Test-Path -LiteralPath $p)) { continue }
  $text = [System.IO.File]::ReadAllText($p)
  foreach ($stale in @('not MSI-packaged', '~429 files', 'MSI ships host + TIP + data + fonts')) {
    if ($text.Contains($stale)) { $violations += "stale claim reintroduced in $f`: $stale" }
  }
}
Write-Host ("check-directives: {0} AGENTS files, {1} violation(s)" -f $agents.Count, $violations.Count)
if ($violations.Count -gt 0) {
  $violations | ForEach-Object { Write-Host "BAD $_" }
  exit 1
}
Write-Host 'PASS: every pinned directive survives; no stale packaging claim.'
exit 0

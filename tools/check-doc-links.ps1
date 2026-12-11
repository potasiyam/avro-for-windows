# check-doc-links.ps1 - verify documentation links after the Wave-5 docs move.
# Scope: Markdown links in *.md, avro-docs URLs in citation-bearing source files
# (*.rs/*.toml/*.ps1/*.yml/*.cs/*.hbs), and the Lessons-index deep-link anchors
# in root AGENTS.md. Inline "§ section" prose citations are not links and are
# tracked by the directive-ledger review, not by this gate.
# Every relative link must resolve to a file in this repo, or be an avro-docs
# GitHub URL whose path appears in the embedded manifest below.
# Excludes .git, nested .wt-* worktrees, target and node_modules by RELATIVE
# path segment — an absolute-path filter would exclude every file when this
# gate is run from a worktree whose own directory happens to be named .wt-*.
# PS 5.1, ASCII only.
$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
$docsBase = 'https://github.com/potasiyam/avro-docs/blob/main/'
$manifest = @(
  'incidents/INCIDENTS.md',
  'research/RESEARCH.md',
  'research/Research-Store-MSI-Precedents-2026-09-22.md',
  'research/Research-Store-TSF-Distribution-2026-10-03.md',
  'plans/Plan-GitHubRelease-Pipeline-2026-11-09.md',
  'plans/Plan-StoreRelease-Pipeline-2026-09-22.md',
  'audits/Comment-Review-Guide.md',
  'architecture/HISTORY.md',
  'audits/Checklist-2026-08-18.md',
  'audits/Codereview-2026-08-14.md',
  'audits/Critique-Config-Mockups-v1v2-2026-09-10.md',
  'audits/Followup-2026-08-14.md',
  'audits/Followup-2026-08-18.md',
  'audits/Followup-2026-08-23.md',
  'plans/archive-Plan-Kanban-Migration-2026-08-20.md',
  'plans/archive-Plan-P1A-Tier0-2026-08-16.md',
  'plans/archive-Plan-SmartRank-Roadmap-2026-09-20.md',
  'plans/archive-Plan-T5c-CandidateWindowInSearch-2026-08-28.md',
  'plans/archive-Plan-T5c-Theme-2026-08-28.md',
  'plans/archive-Plan-WordPrediction-2026-09-11.md',
  'audits/README.md',
  'audits/Report-Audit-LM-SmartRank-2026-09-18.md',
  'audits/Report-Audit-Main-2026-09-18.md',
  'audits/Report-CandidateEngine-Design-2026-09-02.md',
  'audits/Report-Compatibility-Sprint-2026-09-08.md',
  'audits/Report-PerApp-Switch-2026-09-09.md',
  'audits/Report-Progress-2026-08-26.md',
  'audits/Report-ProjectReview-2026-08-24.md',
  'audits/Report-R4-Phase1-2026-08-18.md',
  'audits/Report-SearchHost-Probe-2026-09-09.md',
  'audits/Report-T5-CandidateUI-Survey-2026-08-23.md',
  'audits/Report-T5-Phase1-2026-08-22.md',
  'audits/Report-TraySwitch-Reliability-2026-09-12.md',
  'audits/Report-TSF-Composition-Research-2026-08-26.md',
  'research/archive-Research-Candidate-Engine-Trie-HMM-BPE-Fuzzy-2026-09-02.md',
  'research/archive-Research-TSF-Hosting-Matrix-2026-09-05.md',
  'audits/Review-Config-Mockups-2026-09-10.md',
  'audits/Session-2026-08-16.md',
  'audits/Session-2026-08-22.md',
  'audits/Test-T6a-HostMatrix-2026-09-04.md',
  'assets/mockups/mockups-design/',
  'PROJECT-STATUS.md',
  'meta/manifest.md'
)
$exact = @{}
$prefixes = @()
foreach ($entry in $manifest) {
  if ($entry.EndsWith('/')) { $prefixes += $entry } else { $exact[$entry] = $true }
}
function Test-DocsPath([string]$path) {
  if ($exact.ContainsKey($path)) { return $true }
  foreach ($p in $prefixes) { if ($path.StartsWith($p)) { return $true } }
  return $false
}
# Exclude any OTHER linked worktree by path (not by name): a checkout nested
# under this repo has its own copy of every file, and scanning it would double
# counts and can surface stale copies as false violations.
$repoRoot = (Resolve-Path $repo).Path
$otherWorktrees = @()
$worktreeList = (& git -C $repo worktree list --porcelain 2>$null | Out-String)
foreach ($line in ($worktreeList -split "`r?`n")) {
  if ($line -like 'worktree *') {
    $wt = ($line.Substring(9)).Trim() -replace '/', [IO.Path]::DirectorySeparatorChar
    # A worktree that is an ANCESTOR of this repo (the main checkout) is not
    # "other" — every file here starts with its path, so excluding it would
    # scan zero files. Only siblings/descendants hold duplicate copies.
    $isSelf = [string]::Equals($wt, $repoRoot, [StringComparison]::OrdinalIgnoreCase)
    $isAncestor = $repoRoot.StartsWith($wt + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase)
    if (-not $isSelf -and -not $isAncestor) { $otherWorktrees += $wt }
  }
}
function Test-ScanFile([string]$fullName) {
  foreach ($wt in $otherWorktrees) {
    if ($fullName.StartsWith($wt + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase)) { return $false }
  }
  $rel = $fullName.Substring($repo.Length).TrimStart('\', '/')
  $segments = $rel -split '[\\/]'
  foreach ($segment in $segments) {
    if ($segment -eq '.git' -or $segment -eq 'target' -or $segment -eq 'node_modules' -or $segment -like '.wt-*') { return $false }
  }
  return $true
}
function Get-LinkTargets([string]$line, [hashtable]$defs) {
  $result = @()
  $inline = '(?<!\!)\[[^\]]*\]\(([^)]*)\)'
  foreach ($m in [regex]::Matches($line, $inline)) {
    $t = $m.Groups[1].Value.Trim().Trim('<', '>')
    if ($t -match '\s') { $t = ($t -split '\s')[0] }
    $result += $t
  }
  $work = [regex]::Replace($line, $inline, '')
  $ref = '\[([^\]]+)\]\[([^\]]*)\]'
  foreach ($m in [regex]::Matches($work, $ref)) {
    $label = $m.Groups[2].Value
    if (-not $label) { $label = $m.Groups[1].Value }
    $key = $label.ToLowerInvariant()
    if ($defs.ContainsKey($key)) { $result += $defs[$key] }
  }
  $work = [regex]::Replace($work, $ref, '')
  foreach ($m in [regex]::Matches($work, '\[([^\]]+)\]')) {
    $key = $m.Groups[1].Value.ToLowerInvariant()
    if ($defs.ContainsKey($key)) { $result += $defs[$key] }
  }
  return ,$result
}
$allMd = @(Get-ChildItem -LiteralPath $repo -Recurse -File -Force -Filter '*.md' |
  Where-Object { Test-ScanFile $_.FullName })
if ($allMd.Count -eq 0) {
  Write-Host 'check-doc-links: scanned 0 markdown files - broken scan, refusing to pass.'
  exit 1
}
$violations = @()
$linkCount = 0
# md allowlist (wave-6 lean directive): the repo carries ONLY the instruction,
# readme, and legal md files below. Any other *.md - or a docs/ directory -
# fails the gate: narrative/plans/research/audit docs belong in the avro-docs
# repo, and "we will add just one more doc" is how the tree re-bloats.
$allowedMd = @(
  'AGENTS.md',
  'README.md',
  'PROJECT-STATUS.md',
  'LICENSE.md',
  'THIRD-PARTY-NOTICES.md',
  'data/README.md',
  '.github/AGENTS.md',
  '.github/release-notes-template.md',
  'crates/parser/AGENTS.md',
  'crates/tsf/AGENTS.md',
  'crates/installer/AGENTS.md',
  'tools/AGENTS.md',
  'crates/config-winui/THIRD-PARTY-NOTICES.md',
  # Public-facing policy docs tied to this repo: SignPath Foundation requires
  # a published code signing policy, and the application packet records the
  # OSS signing program we applied to (see PROJECT-STATUS).
  'CODE_SIGNING_POLICY.md',
  'SIGNPATH-APPLICATION.md'
)
$allMdRel = @($allMd | ForEach-Object { $_.FullName.Substring($repo.Length + 1) -replace '\\', '/' })
if (Test-Path -LiteralPath (Join-Path $repo 'docs')) {
  # A physically leftover empty dir (macOS Finder .DS_Store) is not a docs
  # tree; any real file in it is.
  $leftover = @(Get-ChildItem -LiteralPath (Join-Path $repo 'docs') -Recurse -File -Force |
    Where-Object { $_.Name -ne '.DS_Store' })
  if ($leftover.Count -gt 0) {
    $violations += 'docs/ directory exists - narrative docs belong in the avro-docs repo'
  }
}
$outside = @($allMdRel | Where-Object { $allowedMd -notcontains $_ })
if ($outside.Count -gt 0) {
  $violations += ("md files outside the allowlist: {0}" -f ($outside -join ', '))
}
$absent = @($allowedMd | Where-Object { $allMdRel -notcontains $_ })
if ($absent.Count -gt 0) {
  $violations += ("allowlisted md files missing: {0}" -f ($absent -join ', '))
}
foreach ($file in $allMd) {
  $lines = [System.IO.File]::ReadAllLines($file.FullName)
  $defs = @{}
  foreach ($line in $lines) {
    $dm = [regex]::Match($line, '^\s*\[([^\]]+)\]:\s*(\S+)')
    if ($dm.Success) { $defs[$dm.Groups[1].Value.ToLowerInvariant()] = $dm.Groups[2].Value }
  }
  $rel = $file.FullName.Substring($repo.Length + 1)
  for ($i = 0; $i -lt $lines.Count; $i++) {
    $line = $lines[$i]
    if ($line -match '^\s*\[[^\]]+\]:') { continue }
    foreach ($target in (Get-LinkTargets $line $defs)) {
      if (-not $target -or $target.StartsWith('#')) { continue }
      $linkCount++
      # Regression guard (#128 PR2 review): numbered Lessons-index entries must
      # keep their deep-link anchor; a flattened URL opens the file top silently.
      if ($file.Name -eq 'AGENTS.md' -and $line -match '^\s*\d+\. \[' -and $target.StartsWith($docsBase + 'incidents/INCIDENTS.md') -and $target -notmatch '#') {
        $violations += "${rel}:$($i + 1): Lessons-index link lost its anchor: $target"
      }
      if ($target.StartsWith($docsBase)) {
        $tail = $target.Substring($docsBase.Length)
        $path = ($tail -split '[#?]')[0]
        if (-not (Test-DocsPath $path)) {
          $violations += "${rel}:$($i + 1): avro-docs path not in manifest: $path"
        }
        continue
      }
      if ($target -match '^[A-Za-z][A-Za-z0-9+.-]*:') { continue }
      $path = [uri]::UnescapeDataString(($target -split '[#?]')[0])
      if (-not $path) { continue }
      if ($path.StartsWith('/')) {
        $full = Join-Path $repo $path.TrimStart('/', '\')
      } else {
        $full = Join-Path (Split-Path -Parent $file.FullName) $path
      }
      $full = [System.IO.Path]::GetFullPath($full)
      $inside = $full.StartsWith($repo + [System.IO.Path]::DirectorySeparatorChar,
        [System.StringComparison]::OrdinalIgnoreCase)
      if (-not $inside -or -not (Test-Path -LiteralPath $full)) {
        $violations += "${rel}:$($i + 1): unresolved link: $target"
      }
    }
  }
}
# Every avro-docs URL in ANY text file (bare URLs in stub prose, § citations in
# source comments, Markdown targets) must name a manifest path. This closes the
# md-only gap from the #128 PR2 review without duplicating the link parser.
$scanExt = @('.md', '.rs', '.toml', '.ps1', '.yml', '.yaml', '.cs', '.hbs')
$urlPattern = [regex]::Escape($docsBase) + '[A-Za-z0-9_./?#=&;:+-]+'
$allScan = @(Get-ChildItem -LiteralPath $repo -Recurse -File -Force |
  Where-Object { $scanExt -contains $_.Extension -and (Test-ScanFile $_.FullName) })
foreach ($file in $allScan) {
  $rel = $file.FullName.Substring($repo.Length + 1)
  $lines = [System.IO.File]::ReadAllLines($file.FullName)
  for ($i = 0; $i -lt $lines.Count; $i++) {
    foreach ($m in [regex]::Matches($lines[$i], $urlPattern)) {
      $linkCount++
      $path = ($m.Value.Substring($docsBase.Length).TrimEnd('.') -split '[#?]')[0]
      if (-not $path) { continue }
      if (-not (Test-DocsPath $path)) {
        $violations += "${rel}:$($i + 1): avro-docs path not in manifest (text scan): $path"
      }
    }
  }
}
Write-Host ("check-doc-links: scanned {0} md + {1} text files, {2} links, {3} violation(s)" -f $allMd.Count, $allScan.Count, $linkCount, $violations.Count)
if ($violations.Count -gt 0) {
  $violations | ForEach-Object { Write-Host "BAD $_" }
  exit 1
}
Write-Host 'PASS: every Markdown link resolves in-repo or names a manifest avro-docs path.'
exit 0

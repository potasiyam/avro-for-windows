# tools/release-notes.ps1 - owns the ENTIRE GitHub release-notes body.
#
# The body is the changelog delta (computed from git history) PREPENDED to
# the install/contents/limitations/licenses/SHA256 template that used to be
# hard-coded in tools/release.ps1's notes block (moved here verbatim, with
# the SHA256 line made parametric). PS 5.1-compatible, pure-ASCII source.
#
# Delta section shape:
#
#   ## Changes since <previous-tag>
#
#   **Breaking changes**
#   - (#37) config schema v2
#
#   **Features**
#   - (#41) next-word prediction
#
#   **Fixes**
#   - (#40) autocorrect overwrites the exact row
#
#   **Performance**
#   - (#8) faster candidate lookup
#
#   **Other changes**
#   - (#39) release checklist for alpha.10
#
#   **Full diff:** https://github.com/<owner>/<repo>/compare/<base>...<tag>
#
# Rules:
#   - The range log is FULL (not first-parent) with --no-merges, so changes
#     merged in from main appear and merge commits themselves are dropped.
#   - Conventional prefixes (^type(scope)?!:) route each subject into a
#     FIXED section order: Breaking changes (a '!' marker or a
#     'BREAKING CHANGE:' footer in the body), Features (feat), Fixes (fix,
#     revert), Performance (perf), Other changes (docs, refactor and any
#     unknown type - never silently dropped). chore, ci, test and build are
#     dropped.
#   - PR numbers are NOT looked up via the API: the trailing '(#N)' already
#     present in squash-merge subjects is kept verbatim.
#   - Subjects dedupe case-insensitively on the trimmed subject, keeping
#     the first (cherry-pick copies collapse).
#   - The BASE tag is the immediately older v* tag by VERSION order,
#     regardless of ancestry: `git tag --list 'v[0-9]*' --sort=-v:refname`
#     lists the tags newest-first, and the entry after the release tag is
#     the base. The list is version-sorted with `versionsort.suffix=-`
#     pinned because git otherwise ranks a same-base PRERELEASE above its
#     final (`v0.0.1-rc1` after `v0.0.1`), which would make the first
#     stable tag look like the oldest one; the pin APPENDS to any existing
#     versionsort.suffix entries, so a user's global versionsort.* config
#     can no longer re-order the list in practice (only an explicitly
#     configured empty-string suffix could still interfere). Version order
#     subsumes the old --first-parent rationale (a newer tag can never be
#     the base) and additionally catches a release-branch tag whose
#     content shipped but which is not an ancestor of main (the old
#     describe --first-parent walk never sees it). If the release tag
#     itself is not in the list (a dispatch rehearsal with an arbitrary
#     -Tag), the old describe-based lookup stays as fallback; no base at
#     all renders first-release mode.
#   - Shallow clones fail closed: describe/log on missing history silently
#     read as "no changes".
#   - Output hygiene: non-ASCII sanitized to '?', LF-only line endings,
#     exactly one trailing newline, written as ASCII bytes.
#
# Usage:
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools\release-notes.ps1 `
#     -Tag v0.0.1-alpha.10 -Sha256 <hash> -ArtifactName AvroKeyboard-0.0.1-alpha.10.msi `
#     -OutFile release-notes.md
param(
  [string]$Tag = '',               # required: the release tag being cut
  [string]$RepoSlug = '',          # optional: owner/repo for the compare link; '' = parse `git remote get-url origin` (https and ssh forms)
  [string]$Sha256 = '',            # optional: artifact checksum rendered into the template's SHA256 line
  [string]$ArtifactName = '',      # optional: when set, the line becomes 'SHA256 (<name>): <hash>'
  [string]$OutFile = '',           # required: where the notes are written
  [string]$RepoDir = ''            # optional: repo to read; '' = the repo this script lives in (parent of tools\). Tests point it at fixture repos.
)
$ErrorActionPreference = 'Stop'

if (-not $Tag) { Write-Error '-Tag is required (e.g. -Tag v0.0.1-alpha.10)'; exit 1 }
if (-not $OutFile) { Write-Error '-OutFile is required'; exit 1 }
if (-not $RepoDir) { $RepoDir = Split-Path -Parent $PSScriptRoot }
if (-not (Test-Path (Join-Path $RepoDir '.git'))) {
  Write-Error "not a git repository: $RepoDir"; exit 1
}
if (-not (Get-Command git -ErrorAction SilentlyContinue)) {
  Write-Error 'git not found on PATH'; exit 1
}

# Run git with byte-level capture. PowerShell text pipelines re-encode
# native output, and the range log is NUL-delimited, so stdout is read as
# UTF-8 directly. --no-pager stays on every call that could page; capture
# through a pipe never pages anyway, but the flag is the discipline.
function Invoke-GitCapture {
  param([Parameter(Mandatory = $true)][string]$Directory, [Parameter(Mandatory = $true)][string[]]$GitArgs)
  $psi = New-Object System.Diagnostics.ProcessStartInfo
  $psi.FileName = 'git'
  # Pin the log encoding: a user/global i18n.logoutputencoding would make git
  # emit non-UTF-8 bytes that the UTF-8 reader below cannot decode.
  $quoted = @('-c', 'i18n.logoutputencoding=UTF-8')
  # Args are flags/refnames/ranges only (refnames cannot hold spaces or
  # backslashes), so the simple quoting below is not reached by hostile input.
  foreach ($a in $GitArgs) {
    if ($a -match '\s') { $quoted += ('"' + ($a -replace '"', '\"') + '"') } else { $quoted += $a }
  }
  $psi.Arguments = ($quoted -join ' ')
  $psi.WorkingDirectory = $Directory
  $psi.UseShellExecute = $false
  $psi.CreateNoWindow = $true
  $psi.RedirectStandardOutput = $true
  $psi.RedirectStandardError = $true
  $psi.StandardOutputEncoding = New-Object System.Text.UTF8Encoding($false)
  $psi.StandardErrorEncoding = New-Object System.Text.UTF8Encoding($false)
  $proc = [System.Diagnostics.Process]::Start($psi)
  # stderr via the async reader: a full stderr pipe can deadlock a sync
  # stdout read. git's stderr is small, but the pattern is cheap insurance.
  $errTask = $proc.StandardError.ReadToEndAsync()
  $stdout = $proc.StandardOutput.ReadToEnd()
  $stderr = $errTask.GetAwaiter().GetResult()
  $proc.WaitForExit()
  return @{ ExitCode = $proc.ExitCode; StdOut = $stdout; StdErr = $stderr.TrimEnd() }
}

function Invoke-GitOrThrow {
  param([Parameter(Mandatory = $true)][string[]]$GitArgs)
  $r = Invoke-GitCapture -Directory $RepoDir -GitArgs $GitArgs
  if ($r.ExitCode -ne 0) {
    Write-Error ('git ' + ($GitArgs -join ' ') + " failed (exit $($r.ExitCode)): $($r.StdErr)")
    exit 1
  }
  return $r.StdOut
}

# --- Shallow guard (FIRST: a shallow clone silently reads as "no changes") ---
$isShallow = (Invoke-GitOrThrow @('rev-parse', '--is-shallow-repository')).Trim()
if ($isShallow -eq 'true') {
  Write-Error ("release notes need full history, but '$RepoDir' is a shallow clone - " +
    'run: git fetch --unshallow  (in CI: set fetch-depth: 0 on the checkout step)')
  exit 1
}

# --- HEAD vs tag drift warning (dispatch runs on a branch; CI tag runs match) ---
$headCommit = (Invoke-GitOrThrow @('rev-parse', 'HEAD')).Trim()
$tagParsed = Invoke-GitCapture -Directory $RepoDir -GitArgs @('rev-parse', ($Tag + '^{commit}'))
if ($tagParsed.ExitCode -ne 0) {
  Write-Warning "tag '$Tag' not found locally - skipping the HEAD/tag drift check"
} elseif ($tagParsed.StdOut.Trim() -ne $headCommit) {
  Write-Warning ("HEAD ($headCommit) differs from $Tag ($($tagParsed.StdOut.Trim())) - " +
    'the delta is computed against HEAD, not the tag')
}

# --- Base: the next-older v* tag by VERSION order, across ALL tags ---
# --sort=-v:refname lists v-tags newest-first by version, so the entry
# AFTER the release tag is its version predecessor even when that tag
# lives on a release branch that never merged back into main (a describe
# --first-parent walk cannot see it). versionsort.suffix=- is PINNED on
# the call: git's plain version sort ranks a same-base prerelease ABOVE
# its final (v0.0.1-rc1 after v0.0.1), which would make the first stable
# tag the LAST list entry and silently render first-release mode; the
# pin APPENDS to any existing versionsort.suffix entries, so a global
# versionsort.* config can no longer re-order the list in practice (only
# an explicitly configured empty-string suffix could still interfere).
# Deterministic: the immediately older v* tag by version order,
# regardless of ancestry.
$vTags = Invoke-GitCapture -Directory $RepoDir -GitArgs @(
  '-c', 'versionsort.suffix=-', '--no-pager', 'tag', '--list', 'v[0-9]*',
  '--sort=-v:refname')
$base = ''
$tagInList = $false
if ($vTags.ExitCode -eq 0 -and $vTags.StdOut.Trim()) {
  $names = @($vTags.StdOut.Trim() -split "`n")
  for ($i = 0; $i -lt $names.Count; $i++) {
    if ($names[$i].Trim() -ceq $Tag) {
      $tagInList = $true
      if ($i + 1 -lt $names.Count) { $base = $names[$i + 1].Trim() }
      break
    }
  }
}
if (-not $base -and -not $tagInList) {
  # The release tag is not a v* tag at all (e.g. a dispatch rehearsal with
  # an arbitrary -Tag): keep the old first-parent describe lookup so
  # rehearsal behaviour is unchanged.
  $describe = Invoke-GitCapture -Directory $RepoDir -GitArgs @(
    '--no-pager', 'describe', '--tags', '--abbrev=0', '--first-parent',
    '--match=v[0-9]*', ('--exclude=' + $Tag), 'HEAD')
  if ($describe.ExitCode -eq 0 -and $describe.StdOut.Trim()) {
    $base = $describe.StdOut.Trim()
  }
}

$mode = 'delta'
$baseCommit = ''
if ($base) {
  $baseCommit = (Invoke-GitOrThrow @('rev-parse', ($base + '^{commit}'))).Trim()
  if ($baseCommit -eq $headCommit) {
    # Re-tag of the same commit: distance 0. Never render a silent empty
    # section - the explicit line below is the whole delta.
    $mode = 'no-changes'
  }
} else {
  # No previous v* tag on the chain: first release, render full history.
  $mode = 'first-release'
}

# --- Repo slug for the compare link (only needed when a base tag exists; a
# first-release repo may not even have an origin remote) ---
if (-not $RepoSlug -and $base) {
  $remote = (Invoke-GitOrThrow @('remote', 'get-url', 'origin')).Trim()
  if ($remote -match '^https?://[^/]+/([^/]+?)/([^/]+?)(?:\.git)?/?$') {
    $RepoSlug = $Matches[1] + '/' + $Matches[2]
  } elseif ($remote -match '^(?:ssh://)?[^@/]+@[^:/]+[:/](.+?)(?:\.git)?/?$') {
    $RepoSlug = $Matches[1]
  } else {
    Write-Error "cannot parse an owner/repo slug from origin '$remote' - pass -RepoSlug owner/repo"
    exit 1
  }
}

# --- Range log (FULL, --no-merges) + conventional-commit parsing ---
$sectionOrder = @('Breaking changes', 'Features', 'Fixes', 'Performance', 'Other changes')
$sections = @{}
$rangeCommits = 0
$bulletCount = 0
$dropCount = 0
$dedupeCount = 0
$seenSubjects = @{}

if ($mode -ne 'no-changes') {
  $logArgs = @('--no-pager', 'log', '--no-merges', '--format=%s%x00%b%x00')
  if ($mode -eq 'delta') { $logArgs += ($base + '..HEAD') } else { $logArgs += 'HEAD' }
  $raw = Invoke-GitOrThrow $logArgs
  $parts = $raw.Split([char]0)
  for ($i = 0; $i + 1 -lt $parts.Count; $i += 2) {
    $subject = $parts[$i].Trim()
    $body = $parts[$i + 1]
    if (-not $subject) { continue }
    $rangeCommits++
    $key = $subject.ToLowerInvariant()
    if ($seenSubjects.ContainsKey($key)) { $dedupeCount++; continue }
    $seenSubjects[$key] = $true

    $type = ''
    $rest = $subject
    $isBang = $false
    $m = [regex]::Match($subject, '^(?<type>[A-Za-z][A-Za-z0-9_-]*)(\((?<scope>[^)]*)\))?(?<bang>!)?:\s*(?<rest>.*)$')
    if ($m.Success) {
      $type = $m.Groups['type'].Value.ToLowerInvariant()
      $isBang = $m.Groups['bang'].Success
      $rest = $m.Groups['rest'].Value.Trim()
    }
    # Uppercase only, per the conventional-commit footer spec: -match is
    # case-INSENSITIVE in PowerShell, so use the .NET regex explicitly.
    $breakingBody = [regex]::IsMatch($body, '(?m)^BREAKING[ -]CHANGE:')
    if ($isBang -or $breakingBody) {
      $section = 'Breaking changes'
    } elseif ($type -eq 'feat') {
      $section = 'Features'
    } elseif ($type -eq 'fix' -or $type -eq 'revert') {
      $section = 'Fixes'
    } elseif ($type -eq 'perf') {
      $section = 'Performance'
    } elseif ($type -eq 'chore' -or $type -eq 'ci' -or $type -eq 'test' -or $type -eq 'build') {
      $dropCount++
      continue
    } else {
      $section = 'Other changes'
    }
    if (-not $sections.ContainsKey($section)) {
      $sections[$section] = New-Object System.Collections.Generic.List[string]
    }
    [void]$sections[$section].Add($rest)
    $bulletCount++
  }
}

# --- Render: delta PREPENDED to the (moved) template ---
$lines = New-Object System.Collections.Generic.List[string]
if ($mode -eq 'first-release') {
  $lines.Add('## Changes since project start (first release)')
  $lines.Add('')
} elseif ($mode -eq 'no-changes') {
  $lines.Add('## Changes since ' + $base)
  $lines.Add('')
  $lines.Add('No changes since ' + $base + '.')
  $lines.Add('')
} else {
  $lines.Add('## Changes since ' + $base)
  $lines.Add('')
}
if ($mode -ne 'no-changes') {
  foreach ($sec in $sectionOrder) {
    if ($sections.ContainsKey($sec)) {
      $lines.Add('**' + $sec + '**')
      foreach ($b in $sections[$sec]) { $lines.Add('- ' + $b) }
      $lines.Add('')
    }
  }
}
if ($base) {
  $lines.Add('**Full diff:** https://github.com/' + $RepoSlug + '/compare/' + $base + '...' + $Tag)
  $lines.Add('')
}

# Template moved verbatim from tools/release.ps1's notes block (the SHA256
# line is appended parametrically below; the em dash in the licenses line is
# ASCII now so the -Encoding Ascii output does not '?' it).
$template = @'
Avro Keyboard for Windows (Bangla phonetic IME) - Windows installer.

**Install:** run the MSI (per-machine, needs admin). Windows 10 1809+ / Windows 11.
Select "Avro Phonetic" in Win+Space, or press Ctrl+F12 to toggle. Close any other
Avro/keyboard-translator app first.

**Contents:** TSF text service (AvroKeyboard.dll), always-on tray host,
Bangla word database + autocorrect dictionary, the LM pack (word completion,
next-word prediction and SmartRank are OFF by default; enable them in
Settings), and Kalpurush (OFL)
+ Siyam Rupali (GPL-3.0) fonts.

**Known limitations in this build:**
- The binaries are NOT yet code-signed - SmartScreen shows "Windows protected
  your PC" on first download. Verify the checksum below.
- The WinUI settings app IS included in this MSI (NativeAOT, so it needs no
  .NET runtime), but it needs the Windows App SDK runtime, which this MSI
  does not install. On a machine without that runtime the settings app will
  not start (typing is unaffected). The setup bundle that the release job builds and attaches to each release chains the sha256-pinned Windows App SDK 1.8 runtime, so use the bundle on a machine without that runtime.

Licenses: MPL-2.0 (code), SIL OFL 1.1 (Kalpurush), GPL-3.0 (Siyam Rupali),
CC-BY-4.0 (LM-pack counts derived from hishab/titulm-bangla-corpus, with
modifications - see data\lm\ATTRIBUTION.txt after install).
'@
foreach ($t in ($template -split "`r?`n")) { [void]$lines.Add($t) }
[void]$lines.Add('')
if ($ArtifactName) {
  [void]$lines.Add('SHA256 (' + $ArtifactName + '): ' + $Sha256)
} else {
  [void]$lines.Add('SHA256: ' + $Sha256)
}

# --- Hygiene: LF-only, non-ASCII -> '?', exactly one trailing newline ---
$text = ($lines -join "`n") + "`n"
$text = $text -replace "`r`n", "`n"
$text = [regex]::Replace($text, "[^\x20-\x7E`n`t]", '?')

$fullOut = $OutFile
if (-not [System.IO.Path]::IsPathRooted($fullOut)) {
  $fullOut = Join-Path (Get-Location).Path $fullOut
}
$parent = Split-Path -Parent $fullOut
if ($parent) { [void][System.IO.Directory]::CreateDirectory($parent) }
[System.IO.File]::WriteAllText($fullOut, $text, [System.Text.Encoding]::ASCII)

Write-Host ('release-notes: tag=' + $Tag + ' base=' + ($(if ($base) { $base } else { '(none)' })) +
  ' mode=' + $mode + ' range-commits=' + $rangeCommits + ' bullets=' + $bulletCount +
  ' dropped(chore/ci/test/build)=' + $dropCount + ' deduped=' + $dedupeCount)
Write-Host ('release-notes: wrote ' + $fullOut + ' (' + [System.Text.Encoding]::ASCII.GetByteCount($text) + ' bytes)')
exit 0

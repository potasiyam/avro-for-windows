# tools/tests/test-release-notes.ps1 - plain PowerShell test runner (NO Pester)
# for tools/release-notes.ps1. Builds deterministic fixture repos (the
# shared builder plus inline fixtures) and asserts the nine contracts:
#   1. base(v0.0.1-alpha.10) == v0.0.1-alpha.9 despite the newer mainline
#      tag v0.0.9 merged in on a side branch (version order keeps a newer
#      tag out of the base); the junk tag scratch-1 is ignored.
#   2. base(v0.0.1-alpha.9) == v0.0.1-alpha.8 with alpha.8 LIGHTWEIGHT.
#   3. A single-tag repo renders first-release mode (full history, explicit
#      header, no compare link) and needs no origin remote.
#   4. Byte-exact match against golden/alpha10.md (section order, chore drop,
#      unknown type -> Other, breaking via '!' AND via body, dedupe, no merge
#      commits, non-ASCII subject sanitized to '?', compare link, LF-only,
#      ASCII bytes, one trailing newline).
#   5. Re-tagging the same commit renders the explicit
#      'No changes since <base>.' line - never a silent empty section.
#   6. A depth-1 clone exits non-zero with the actionable
#      'git fetch --unshallow' message and writes no notes file.
#   7. Two runs are byte-identical.
#   8. A release-branch tag that never merged into main is still the base:
#      the base is the newest v* tag by VERSION order older than the
#      release tag, across ALL tags (alpha.2 -> base of alpha.3).
#   9. The first STABLE tag ranks above its prereleases: the tag list is
#      version-sorted with versionsort.suffix=- pinned, so
#      base(v0.0.1) == v0.0.1-alpha.2 instead of a silent first-release
#      mode.
# Temp root: $env:AVRO_TEST_TMP overrides; fallback is the machine temp dir.
# Usage:
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools\tests\test-release-notes.ps1 [-Keep]
param([switch]$Keep)
$ErrorActionPreference = 'Stop'

$toolsDir = Split-Path -Parent $PSScriptRoot
$notesScript = Join-Path $toolsDir 'release-notes.ps1'
$builder = Join-Path $PSScriptRoot 'build-release-notes-fixture.ps1'
$goldenPath = Join-Path $PSScriptRoot 'golden\alpha10.md'
# Fixed checksum baked into the golden file (the notes must not depend on any
# real artifact hash to be reproducible).
$goldenSha = 'a1b2c3d4e5f6a7b8a1b2c3d4e5f6a7b8a1b2c3d4e5f6a7b8a1b2c3d4e5f6a7b8'

$script:pass = 0
$script:fail = 0
function Check {
  param([string]$Name, [bool]$Ok, [string]$Detail = '')
  if ($Ok) {
    $script:pass++
    Write-Host ('PASS ' + $Name)
  } else {
    $script:fail++
    Write-Host ('FAIL ' + $Name + ($(if ($Detail) { '  [' + $Detail + ']' } else { '' })))
  }
}

foreach ($required in @($notesScript, $builder, $goldenPath)) {
  if (-not (Test-Path -LiteralPath $required)) {
    Write-Error ('required file missing: ' + $required)
    exit 1
  }
}

# --- temp root: env override with a local fallback, GUID-isolated ---
$tmpBase = $env:AVRO_TEST_TMP
if (-not $tmpBase) {
  $tmpBase = [System.IO.Path]::GetTempPath()
}
$runDir = Join-Path $tmpBase ('avro-release-notes-tests-' + [guid]::NewGuid().ToString('N'))
[void][System.IO.Directory]::CreateDirectory($runDir)
Write-Host ('test run dir: ' + $runDir)

function Invoke-Notes {
  param([string]$Dir, [string]$Tag, [string]$OutFile, [string]$Slug = '', [string]$Sha = '', [string]$Artifact = '', [switch]$Capture)
  $argList = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $notesScript, '-Tag', $Tag, '-OutFile', $OutFile, '-RepoDir', $Dir)
  if ($Slug) { $argList += @('-RepoSlug', $Slug) }
  if ($Sha) { $argList += @('-Sha256', $Sha) }
  if ($Artifact) { $argList += @('-ArtifactName', $Artifact) }
  if ($Capture) {
    $prev = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    $text = (& powershell.exe @argList 2>&1 | Out-String)
    $ErrorActionPreference = $prev
    return @{ Exit = $LASTEXITCODE; Text = $text }
  }
  & powershell.exe @argList | Out-Null
  return @{ Exit = $LASTEXITCODE; Text = '' }
}

function New-TestFixture {
  param([string]$Name)
  $dest = Join-Path $runDir $Name
  & powershell.exe -NoProfile -ExecutionPolicy Bypass -File $builder -Dest $dest | Out-Null
  if ($LASTEXITCODE -ne 0) {
    Write-Error ('fixture build failed: ' + $Name)
    exit 1
  }
  return $dest
}

# --- fixture + the alpha.10 run (assertions 1, 4) ---
$fx = New-TestFixture -Name 'fixture'
$out10 = Join-Path $runDir 'alpha10.md'
$r10 = Invoke-Notes -Dir $fx -Tag 'v0.0.1-alpha.10' -OutFile $out10 -Slug 'example/fixture' -Sha $goldenSha -Artifact 'AvroKeyboard-0.0.1-alpha.10.msi'
Check 'alpha.10 notes run exits 0' ($r10.Exit -eq 0)
$text10 = [System.IO.File]::ReadAllText($out10)
$bytes10 = [System.IO.File]::ReadAllBytes($out10)

Check '1. base(v0.0.1-alpha.10) == v0.0.1-alpha.9 (newer mainline tag v0.0.9 not taken)' ($text10.StartsWith('## Changes since v0.0.1-alpha.9'))
Check '1b. junk tag scratch-1 ignored' (-not $text10.Contains('scratch-1'))

# --- assertion 2 + the alpha.9 range sub-checks ---
# CI checks out the TAG itself, so HEAD must BE the alpha.9 commit here:
# with HEAD still at the alpha.10 commit, describe would correctly pick the
# distance-0 tag (alpha.10) and report no-changes instead. Detach on a
# dedicated fixture so the alpha.10 runs above stay byte-stable.
$fx9 = New-TestFixture -Name 'fixture-a9'
& git -C $fx9 checkout --quiet --detach v0.0.1-alpha.9
if ($LASTEXITCODE -ne 0) { Write-Error 'detaching at v0.0.1-alpha.9 failed'; exit 1 }
$out9 = Join-Path $runDir 'alpha9.md'
$r9 = Invoke-Notes -Dir $fx9 -Tag 'v0.0.1-alpha.9' -OutFile $out9 -Slug 'example/fixture'
Check 'alpha.9 notes run exits 0' ($r9.Exit -eq 0)
$text9 = [System.IO.File]::ReadAllText($out9)
Check '2. base(v0.0.1-alpha.9) == v0.0.1-alpha.8 with alpha.8 lightweight' ($text9.StartsWith('## Changes since v0.0.1-alpha.8'))
Check '2b. alpha.9 delta: merged-in perf kept, (#12) duplicate deduped, chore dropped, breaking present, merge dropped' (
  ($text9.Contains('**Performance**')) -and
  ($text9.Contains('- (#8) faster candidate lookup')) -and
  (([regex]::Matches($text9, [regex]::Escape('(#12)')).Count -eq 1)) -and
  (-not $text9.Contains('(#10)')) -and
  ($text9.Contains('- (#11) new engine API')) -and
  (-not $text9.Contains('merge side-a')))

# --- assertion 4: golden byte-exact + hygiene + content spot checks ---
$gb = [System.IO.File]::ReadAllBytes($goldenPath)
$same = ([Convert]::ToBase64String($gb) -eq [Convert]::ToBase64String($bytes10))
Check '4. alpha.10 notes are BYTE-EXACT vs golden/alpha10.md' $same ($(if (-not $same) { 'see ' + $out10 + ' vs ' + $goldenPath }))
Check '4a. LF-only (no CR bytes)' ([Array]::IndexOf($bytes10, [byte]13) -lt 0)
$nonAscii = 0
foreach ($b in $bytes10) { if ($b -gt 127) { $nonAscii++ } }
Check '4b. pure ASCII bytes' ($nonAscii -eq 0)
Check '4c. exactly one trailing newline' (($bytes10[$bytes10.Length - 1] -eq 10) -and ($bytes10[$bytes10.Length - 2] -ne 10))
$iBreaking = $text10.IndexOf('**Breaking changes**')
$iFeatures = $text10.IndexOf('**Features**')
$iFixes = $text10.IndexOf('**Fixes**')
$iPerf = $text10.IndexOf('**Performance**')
$iOther = $text10.IndexOf('**Other changes**')
$iDiff = $text10.IndexOf('**Full diff:**')
Check '4d. section order Breaking<Features<Fixes<Other<FullDiff, no empty Performance section' (($iBreaking -lt $iFeatures) -and ($iFeatures -lt $iFixes) -and ($iFixes -lt $iOther) -and ($iOther -lt $iDiff) -and ($iPerf -lt 0))
Check '4e. breaking via ! marker AND via body footer' (($text10.Contains('- (#37) config schema v2')) -and ($text10.Contains('- (#34) renegotiated handshake')))
Check '4f. chore dropped' (-not $text10.Contains('(#36)'))
Check '4g. unknown type lands in Other, non-ASCII subject sanitized to ?' ($text10.Contains('- (#35) caf? experiment ? more wip'))
Check '4h. (#38) duplicate deduped to one bullet' (([regex]::Matches($text10, [regex]::Escape('(#38)')).Count -eq 1))
Check '4i. merge commits dropped but the merged-in change kept (FULL range log)' ((-not $text10.Contains('merge main into branch')) -and ($text10.Contains('- (#39) release checklist for alpha.10')))
Check '4j. compare link names base...tag' ($text10.Contains('**Full diff:** https://github.com/example/fixture/compare/v0.0.1-alpha.9...v0.0.1-alpha.10'))
Check '4k. exactly 7 bullets' (([regex]::Matches($text10, '(?m)^- \(')).Count -eq 7)

# --- assertion 3: single-tag repo -> first-release mode ---
$single = Join-Path $runDir 'single'
& git init --quiet -b main $single
if ($LASTEXITCODE -ne 0) { Write-Error 'git init (single-tag fixture) failed'; exit 1 }
& git -C $single config user.name 'Fixture Author'
& git -C $single config user.email 'fixture@example.com'
& git -C $single config commit.gpgsign false
$env:GIT_AUTHOR_DATE = '2026-01-01T00:00:00 +0000'
$env:GIT_COMMITTER_DATE = '2026-01-01T00:00:00 +0000'
Set-Content -LiteralPath (Join-Path $single 'r.txt') -Value 'root' -Encoding Ascii -NoNewline
& git -C $single add -- r.txt
& git -C $single commit --quiet -m 'feat: (#1) the only feature'
& git -C $single tag v0.0.1-alpha.1
$out3 = Join-Path $runDir 'single.md'
$r3 = Invoke-Notes -Dir $single -Tag 'v0.0.1-alpha.1' -OutFile $out3
Check '3. single-tag repo (no origin remote) exits 0' ($r3.Exit -eq 0)
$text3 = [System.IO.File]::ReadAllText($out3)
Check '3b. first-release header + full history, no compare link' (($text3.StartsWith('## Changes since project start (first release)')) -and ($text3.Contains('- (#1) the only feature')) -and (-not $text3.Contains('**Full diff:**')))

# --- assertion 8: a release-branch tag that never merged into main ---
# v0.0.1-alpha.2 sits on a side branch off the root and is NOT an ancestor
# of main, yet its content shipped. Cutting v0.0.1-alpha.3 on main must use
# it as the base: the newest v* tag by VERSION order older than the release
# tag, across ALL tags. The old describe --first-parent walk never saw the
# unmerged tag and fell back to v0.0.1-alpha.1: the header and the compare
# link then named the wrong base (in this fixture the bullet list happens
# to match either way - (#1) is alpha.1's own commit, so the base range
# never lists it).
$rb = Join-Path $runDir 'fixture-release-branch'
& git init --quiet -b main $rb
if ($LASTEXITCODE -ne 0) { Write-Error 'git init (release-branch fixture) failed'; exit 1 }
& git -C $rb config user.name 'Fixture Author'
& git -C $rb config user.email 'fixture@example.com'
& git -C $rb config commit.gpgsign false
$env:GIT_AUTHOR_DATE = '2026-01-01T00:30:00 +0000'
$env:GIT_COMMITTER_DATE = '2026-01-01T00:30:00 +0000'
Set-Content -LiteralPath (Join-Path $rb 'r.txt') -Value 'root' -Encoding Ascii -NoNewline
& git -C $rb add -- r.txt
& git -C $rb commit --quiet -m 'feat: (#1) the root feature'
& git -C $rb tag v0.0.1-alpha.1
& git -C $rb checkout --quiet -b release/alpha.2
$env:GIT_AUTHOR_DATE = '2026-01-01T00:31:00 +0000'
$env:GIT_COMMITTER_DATE = '2026-01-01T00:31:00 +0000'
Set-Content -LiteralPath (Join-Path $rb 'f2.txt') -Value 'x' -Encoding Ascii -NoNewline
& git -C $rb add -- f2.txt
& git -C $rb commit --quiet -m 'fix: (#2) the release-branch fix'
& git -C $rb tag v0.0.1-alpha.2
& git -C $rb checkout --quiet main
$env:GIT_AUTHOR_DATE = '2026-01-01T00:32:00 +0000'
$env:GIT_COMMITTER_DATE = '2026-01-01T00:32:00 +0000'
Set-Content -LiteralPath (Join-Path $rb 'f3.txt') -Value 'x' -Encoding Ascii -NoNewline
& git -C $rb add -- f3.txt
& git -C $rb commit --quiet -m 'feat: (#3) the next mainline feature'
& git -C $rb tag v0.0.1-alpha.3
$out8 = Join-Path $runDir 'release-branch.md'
$r8 = Invoke-Notes -Dir $rb -Tag 'v0.0.1-alpha.3' -OutFile $out8 -Slug 'example/fixture'
Check '8. release-branch-tag fixture run exits 0' ($r8.Exit -eq 0)
$text8 = [System.IO.File]::ReadAllText($out8)
Check '8b. base(v0.0.1-alpha.3) == v0.0.1-alpha.2 though alpha.2 never merged into main' ($text8.StartsWith('## Changes since v0.0.1-alpha.2'))
Check '8c. delta lists the mainline (#3) and the compare link names alpha.2, not the unmerged (#2) or shipped (#1)' (($text8.Contains('- (#3) the next mainline feature')) -and ($text8.Contains('**Full diff:** https://github.com/example/fixture/compare/v0.0.1-alpha.2...v0.0.1-alpha.3')) -and (-not $text8.Contains('(#1)')) -and (-not $text8.Contains('(#2)')))

# --- assertion 9: first STABLE tag after prereleases ---
# v0.0.1 must rank ABOVE v0.0.1-alpha.* for the base search: git's plain
# version sort ranks a same-base prerelease ABOVE its final, so without
# the versionsort.suffix=- pin the first stable tag lands LAST in the
# list, the code finds no older entry and silently renders first-release
# mode. The pin makes base(v0.0.1) == v0.0.1-alpha.2.
$st = Join-Path $runDir 'fixture-stable-tag'
& git init --quiet -b main $st
if ($LASTEXITCODE -ne 0) { Write-Error 'git init (stable-tag fixture) failed'; exit 1 }
& git -C $st config user.name 'Fixture Author'
& git -C $st config user.email 'fixture@example.com'
& git -C $st config commit.gpgsign false
$env:GIT_AUTHOR_DATE = '2026-01-01T00:40:00 +0000'
$env:GIT_COMMITTER_DATE = '2026-01-01T00:40:00 +0000'
Set-Content -LiteralPath (Join-Path $st 'r.txt') -Value 'root' -Encoding Ascii -NoNewline
& git -C $st add -- r.txt
& git -C $st commit --quiet -m 'feat: (#1) the root feature'
& git -C $st tag v0.0.1-alpha.1
$env:GIT_AUTHOR_DATE = '2026-01-01T00:41:00 +0000'
$env:GIT_COMMITTER_DATE = '2026-01-01T00:41:00 +0000'
Set-Content -LiteralPath (Join-Path $st 'f2.txt') -Value 'x' -Encoding Ascii -NoNewline
& git -C $st add -- f2.txt
& git -C $st commit --quiet -m 'fix: (#2) the second fix'
& git -C $st tag v0.0.1-alpha.2
$env:GIT_AUTHOR_DATE = '2026-01-01T00:42:00 +0000'
$env:GIT_COMMITTER_DATE = '2026-01-01T00:42:00 +0000'
Set-Content -LiteralPath (Join-Path $st 'f3.txt') -Value 'x' -Encoding Ascii -NoNewline
& git -C $st add -- f3.txt
& git -C $st commit --quiet -m 'feat: (#3) the first stable release'
& git -C $st tag v0.0.1
$out9s = Join-Path $runDir 'stable-tag.md'
$r9s = Invoke-Notes -Dir $st -Tag 'v0.0.1' -OutFile $out9s -Slug 'example/fixture'
Check '9. stable-tag fixture run exits 0' ($r9s.Exit -eq 0)
$text9s = [System.IO.File]::ReadAllText($out9s)
Check '9b. base(v0.0.1) == v0.0.1-alpha.2 (stable ranks above its prereleases)' ($text9s.StartsWith('## Changes since v0.0.1-alpha.2'))
Check '9c. delta lists (#3) and the compare link names v0.0.1-alpha.2...v0.0.1' (($text9s.Contains('- (#3) the first stable release')) -and ($text9s.Contains('**Full diff:** https://github.com/example/fixture/compare/v0.0.1-alpha.2...v0.0.1')))

# --- assertion 5: re-tag of the same commit ---
$fx2 = New-TestFixture -Name 'fixture-retag'
$env:GIT_AUTHOR_DATE = '2026-01-01T00:20:00 +0000'
$env:GIT_COMMITTER_DATE = '2026-01-01T00:20:00 +0000'
& git -C $fx2 tag -a v0.0.1-alpha.11 -m 're-tag of the same commit'
if ($LASTEXITCODE -ne 0) { Write-Error 're-tag failed'; exit 1 }
$out5 = Join-Path $runDir 'retag.md'
$r5 = Invoke-Notes -Dir $fx2 -Tag 'v0.0.1-alpha.11' -OutFile $out5 -Slug 'example/fixture'
Check '5. re-tag of the same commit exits 0' ($r5.Exit -eq 0)
$text5 = [System.IO.File]::ReadAllText($out5)
Check '5b. explicit no-changes line rendered' ($text5.Contains('No changes since v0.0.1-alpha.10.'))
Check '5c. header still names the base' ($text5.StartsWith('## Changes since v0.0.1-alpha.10'))

# --- assertion 6: depth-1 clone fails closed with the actionable message ---
# --no-local forces the smart transport for a local path, so --depth is
# honored (a plain local clone would ignore it); a file:/// URL with a
# Windows drive letter resolves unreliably.
$shallow = Join-Path $runDir 'shallow'
& git clone --quiet --depth 1 --no-local $fx $shallow
if ($LASTEXITCODE -ne 0) { Write-Error 'shallow clone failed'; exit 1 }
$isShallow = (& git -C $shallow rev-parse --is-shallow-repository).Trim()
Check '6d. fixture clone really is depth-1' ($isShallow -eq 'true')
$out6 = Join-Path $runDir 'shallow.md'
$r6 = Invoke-Notes -Dir $shallow -Tag 'v0.0.1-alpha.10' -OutFile $out6 -Slug 'example/fixture' -Capture
Check '6. depth-1 clone exits NON-ZERO' ($r6.Exit -ne 0)
Check '6b. message names git fetch --unshallow' (($r6.Text -match 'fetch --unshallow'))
Check '6c. no notes file written on failure' (-not (Test-Path -LiteralPath $out6))

# --- assertion 7: idempotence ---
$out10b = Join-Path $runDir 'alpha10-again.md'
$r10b = Invoke-Notes -Dir $fx -Tag 'v0.0.1-alpha.10' -OutFile $out10b -Slug 'example/fixture' -Sha $goldenSha -Artifact 'AvroKeyboard-0.0.1-alpha.10.msi'
Check '7. second run exits 0' ($r10b.Exit -eq 0)
$bytes10b = [System.IO.File]::ReadAllBytes($out10b)
Check '7b. two runs byte-identical' ([Convert]::ToBase64String($bytes10) -eq [Convert]::ToBase64String($bytes10b))

Write-Host ('RESULT pass=' + $script:pass + ' fail=' + $script:fail)
if (-not $Keep) {
  try { Remove-Item -LiteralPath $runDir -Recurse -Force -ErrorAction SilentlyContinue } catch {}
}
if ($script:fail -gt 0) { exit 1 }
exit 0

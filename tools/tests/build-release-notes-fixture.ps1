# tools/tests/build-release-notes-fixture.ps1 - deterministic git fixture for
# tools/tests/test-release-notes.ps1 (release-notes.ps1 delta tests).
#
# Builds a small repo whose history exercises every release-notes.ps1 rule:
#   - v0.0.1-alpha.8  lightweight tag on the root commit
#   - squash-style on-branch commits: fix (#12), feat! (#11) breaking,
#     chore (#10) must vanish, wip (#9) unknown type -> Other changes
#   - a cherry-pick duplicate of the (#12) fix (both copies on main so the
#     range dedupe has real material)
#   - a side branch (perf #8) merged before alpha.9 (merge commit dropped
#     by --no-merges, perf bullet survives via the FULL range log)
#   - v0.0.1-alpha.9  annotated tag on that merge
#   - golden-range commits: feat (#41), fix (#40), feat! (#37),
#     chore (#36) must vanish, spike (#35) with NON-ASCII bytes (must be
#     sanitized to '?'), feat (#34) with a 'BREAKING CHANGE:' body footer,
#     a (#38) fix committed twice (dedupe)
#   - docs (#39) on a side branch carrying a NEWER-VERSION tag v0.0.9 that
#     must NOT become the alpha.10 base (the base is the next-older v* tag
#     by VERSION order, so a newer tag is skipped regardless of ancestry)
#   - 'merge main into branch' (dropped as a merge commit), junk tag
#     scratch-1 (ignored: no v[0-9]* match), annotated tag
#     v0.0.1-alpha.10 at HEAD
#
# Determinism: every commit pins GIT_AUTHOR_DATE/GIT_COMMITTER_DATE to a
# distinct minute and the author/committer identity is fixed, so the log
# order (and therefore the golden bytes) is stable across machines.
#
# Usage:
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools\tests\build-release-notes-fixture.ps1 -Dest <dir>
param([string]$Dest = '')
$ErrorActionPreference = 'Stop'
if (-not $Dest) { Write-Error '-Dest <dir> is required'; exit 1 }
if (-not [System.IO.Path]::IsPathRooted($Dest)) {
  $Dest = Join-Path (Get-Location).Path $Dest
}
if (Test-Path -LiteralPath $Dest) { Write-Error "fixture destination already exists: $Dest"; exit 1 }

& git init --quiet -b main $Dest
if ($LASTEXITCODE -ne 0) { Write-Error 'git init failed'; exit 1 }
& git -C $Dest config user.name 'Fixture Author'
& git -C $Dest config user.email 'fixture@example.com'
& git -C $Dest config commit.gpgsign false
& git -C $Dest config tag.gpgsign false
& git -C $Dest config core.autocrlf false
& git -C $Dest remote add origin https://github.com/example/fixture.git

$env:GIT_AUTHOR_NAME = 'Fixture Author'
$env:GIT_AUTHOR_EMAIL = 'fixture@example.com'
$env:GIT_COMMITTER_NAME = 'Fixture Author'
$env:GIT_COMMITTER_EMAIL = 'fixture@example.com'

function New-FixtureCommit {
  param([string]$Subject, [int]$Minute, [string]$File, [string]$Content, [string]$Body = '')
  $date = '2026-01-01T00:' + ('{0:d2}' -f $Minute) + ':00 +0000'
  $env:GIT_AUTHOR_DATE = $date
  $env:GIT_COMMITTER_DATE = $date
  Set-Content -LiteralPath (Join-Path $Dest $File) -Value $Content -Encoding Ascii -NoNewline
  & git -C $Dest add -- $File
  if ($LASTEXITCODE -ne 0) { Write-Error "git add failed: $File"; exit 1 }
  if ($Body) {
    & git -C $Dest commit --quiet -m $Subject -m $Body
  } else {
    & git -C $Dest commit --quiet -m $Subject
  }
  if ($LASTEXITCODE -ne 0) { Write-Error ('git commit failed: ' + $Subject); exit 1 }
}

# minute 00: root + lightweight tag alpha.8
New-FixtureCommit -Subject 'docs: fixture root' -Minute 0 -File 'f00.txt' -Content 'root'
& git -C $Dest tag v0.0.1-alpha.8

# minutes 01-04: squash-style on-branch commits
New-FixtureCommit -Subject 'fix: (#12) crash on empty buffer' -Minute 1 -File 'f01.txt' -Content 'x'
New-FixtureCommit -Subject 'feat!: (#11) new engine API' -Minute 2 -File 'f02.txt' -Content 'x'
New-FixtureCommit -Subject 'chore: (#10) tidy the tree' -Minute 3 -File 'f03.txt' -Content 'x'
New-FixtureCommit -Subject 'wip: (#9) half-done experiment' -Minute 4 -File 'f04.txt' -Content 'x'

# minute 05/06: cherry-pick duplicate of the (#12) fix - the source lives on
# a throwaway branch (unreachable after the pick, like a real cherry-pick);
# the copy lands on main so both copies of the subject sit in the range.
& git -C $Dest checkout --quiet -b side-dup v0.0.1-alpha.8
New-FixtureCommit -Subject 'fix: (#12) crash on empty buffer' -Minute 5 -File 'f05.txt' -Content 'copy-source'
& git -C $Dest checkout --quiet main
$env:GIT_AUTHOR_DATE = '2026-01-01T00:06:00 +0000'
$env:GIT_COMMITTER_DATE = '2026-01-01T00:06:00 +0000'
& git -C $Dest cherry-pick --quiet side-dup
if ($LASTEXITCODE -ne 0) { Write-Error 'cherry-pick of the (#12) duplicate failed'; exit 1 }
& git -C $Dest branch -D side-dup | Out-Null

# minute 07/08: side branch merged before alpha.9
& git -C $Dest checkout --quiet -b side-a
New-FixtureCommit -Subject 'perf: (#8) faster candidate lookup' -Minute 7 -File 'f06.txt' -Content 'x'
& git -C $Dest checkout --quiet main
$env:GIT_AUTHOR_DATE = '2026-01-01T00:08:00 +0000'
$env:GIT_COMMITTER_DATE = '2026-01-01T00:08:00 +0000'
& git -C $Dest merge --quiet --no-ff side-a -m 'merge side-a into main'
if ($LASTEXITCODE -ne 0) { Write-Error 'merge of side-a failed'; exit 1 }
& git -C $Dest branch -D side-a | Out-Null
& git -C $Dest tag -a v0.0.1-alpha.9 -m 'fixture tag: alpha.9'

# minutes 09-16: the golden range
New-FixtureCommit -Subject 'feat: (#41) next-word prediction' -Minute 9 -File 'f07.txt' -Content 'x'
New-FixtureCommit -Subject 'fix: (#40) autocorrect overwrites the exact row' -Minute 10 -File 'f08.txt' -Content 'x'
New-FixtureCommit -Subject 'feat!: (#37) config schema v2' -Minute 11 -File 'f09.txt' -Content 'x'
New-FixtureCommit -Subject 'chore: (#36) release checklist run' -Minute 12 -File 'f10.txt' -Content 'x'
# non-ASCII subject (e-acute + en dash) assembled from char codes so this
# builder file itself stays pure ASCII for PowerShell 5.1.
$spikeSubject = 'spike: (#35) caf' + [char]0xE9 + ' experiment ' + [char]0x2013 + ' more wip'
New-FixtureCommit -Subject $spikeSubject -Minute 13 -File 'f11.txt' -Content 'x'
New-FixtureCommit -Subject 'feat: (#34) renegotiated handshake' -Minute 14 -File 'f12.txt' -Content 'x' -Body 'BREAKING CHANGE: the old handshake is gone.'
New-FixtureCommit -Subject 'fix: (#38) stabilize the mode toggle' -Minute 15 -File 'f13.txt' -Content 'x'
& git -C $Dest checkout --quiet -b side-dup2 v0.0.1-alpha.9
New-FixtureCommit -Subject 'fix: (#38) stabilize the mode toggle' -Minute 15 -File 'f14.txt' -Content 'copy-source'
& git -C $Dest checkout --quiet main
$env:GIT_AUTHOR_DATE = '2026-01-01T00:16:00 +0000'
$env:GIT_COMMITTER_DATE = '2026-01-01T00:16:00 +0000'
& git -C $Dest cherry-pick --quiet side-dup2
if ($LASTEXITCODE -ne 0) { Write-Error 'cherry-pick of the (#38) duplicate failed'; exit 1 }
& git -C $Dest branch -D side-dup2 | Out-Null

# minute 17/18: docs on a side branch with a NEWER mainline tag, then the
# merge, the junk tag, and the alpha.10 release tag at HEAD
& git -C $Dest checkout --quiet -b main-side
New-FixtureCommit -Subject 'docs: (#39) release checklist for alpha.10' -Minute 17 -File 'f15.txt' -Content 'x'
& git -C $Dest tag v0.0.9
& git -C $Dest checkout --quiet main
$env:GIT_AUTHOR_DATE = '2026-01-01T00:18:00 +0000'
$env:GIT_COMMITTER_DATE = '2026-01-01T00:18:00 +0000'
& git -C $Dest merge --quiet --no-ff main-side -m 'merge main into branch'
if ($LASTEXITCODE -ne 0) { Write-Error 'merge of main-side failed'; exit 1 }
& git -C $Dest branch -D main-side | Out-Null
& git -C $Dest tag scratch-1
& git -C $Dest tag -a v0.0.1-alpha.10 -m 'fixture tag: alpha.10'

# Self-check: the non-ASCII subject must have survived the PS -> git
# handoff intact (read raw UTF-8 out of git, not through a text pipeline).
$psi = New-Object System.Diagnostics.ProcessStartInfo
$psi.FileName = 'git'
$psi.Arguments = 'log --no-merges --format=%s v0.0.1-alpha.9..HEAD'
$psi.WorkingDirectory = $Dest
$psi.UseShellExecute = $false
$psi.RedirectStandardOutput = $true
$psi.CreateNoWindow = $true
$psi.StandardOutputEncoding = New-Object System.Text.UTF8Encoding($false)
$proc = [System.Diagnostics.Process]::Start($psi)
$subjects = $proc.StandardOutput.ReadToEnd()
$proc.WaitForExit()
if ($LASTEXITCODE -ne 0) { Write-Error 'self-check git log failed'; exit 1 }
$needle = 'caf' + [char]0xE9 + ' experiment'
if (-not $subjects.Contains($needle)) {
  Write-Error 'self-check failed: the non-ASCII spike subject was mangled on the way into git'
  exit 1
}
Write-Host ('fixture ready: ' + $Dest)
exit 0

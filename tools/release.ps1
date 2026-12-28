# GitHub release pipeline: build the MSI, checksum it, create a GitHub
# Release (DRAFT by default) via the gh CLI, and attach the artifacts.
#
# The payloads are committed in-repo (data\README.md), so CI can reproduce
# the MSI (release.yml); this script stays the LOCAL draft flow - it uses
# your gh login and lets you eyeball the draft before publishing.
#
# Flow:
#   tools\release.ps1                     -> builds MSI, creates DRAFT v0.1.0
#   (verify assets + notes on github.com, then)
#   gh release edit v0.1.0 --draft=false  -> publish
#
# Usage: powershell -NoProfile -ExecutionPolicy Bypass -File tools\release.ps1
#          [-Version 0.1.0] [-Tag vX.Y.Z] [-Repo owner/name] [-Publish] [-DryRun]
param(
  [string]$Version = '',   # '' = read [workspace.package].version from the root Cargo.toml
  [string]$Tag = '',
  [string]$Repo = 'potasiyam/avro-for-windows',
  [string]$NotesFile = '',
  [switch]$Publish,   # create the release visible immediately (default: draft)
  [switch]$DryRun     # build + print the gh command, upload nothing
)
$ErrorActionPreference = 'Stop'
if (-not $Tag) { $Tag = "v$Version" }
$repoRoot = Split-Path -Parent $PSScriptRoot
if (-not $Version) {
  $ws = Get-Content (Join-Path $repoRoot 'Cargo.toml') -Raw
  if ($ws -notmatch '(?ms)\[workspace\.package\][^\[]*?version\s*=\s*"([^"]+)"') {
    Write-Error 'cannot read [workspace.package].version from the root Cargo.toml'; exit 1
  }
  $Version = $Matches[1]
}
$msiName = "AvroKeyboard-$Version.msi"

if (-not (Get-Command gh -ErrorAction SilentlyContinue)) { Write-Error 'gh CLI not found on PATH'; exit 1 }

# Release provenance: warn if the tree does not match a clean commit (released
# binaries should be reproducible from the published source).
$dirty = & git -C $repoRoot status --porcelain
if ($dirty) {
  Write-Warning 'working tree is dirty - artifacts will not match a clean commit:'
  $dirty | ForEach-Object { Write-Warning "  $_" }
}

# 1. build (verifies committed payloads, cargo release, wix)
& (Join-Path $PSScriptRoot 'build-msi.ps1') -Version $Version
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
$msi = Join-Path $repoRoot "target\release\$msiName"
if (-not (Test-Path $msi)) { Write-Error "MSI not found after build: $msi"; exit 1 }

# 2. sha256 sidecar (sha256sum format)
$hash = (Get-FileHash -Algorithm SHA256 $msi).Hash.ToLowerInvariant()
$shaFile = "$msi.sha256"
"$hash  $msiName" | Set-Content -NoNewline -Encoding ascii $shaFile
Write-Host "SHA256: $hash"

# 3. release notes - tools\release-notes.ps1 owns the ENTIRE body: the
#    changelog delta since the previous tag (computed from git) PREPENDED to
#    the install/contents/limitations/licenses/SHA256 template that used to
#    be hard-coded here. -NotesFile still overrides with a fully external
#    file; the gh release create --notes-file step below is unchanged.
if (-not $NotesFile) {
  $NotesFile = Join-Path $env:TEMP "avro-release-notes-$Version.md"
  # The delta needs the previous tag: refresh tags first. Non-fatal - a
  # failed fetch (offline) only warns and the notes fall back to locally
  # known tags. GIT_TERMINAL_PROMPT=0 so a hidden credential prompt fails
  # fast instead of hanging the release.
  $env:GIT_TERMINAL_PROMPT = '0'
  $eapFetch = $ErrorActionPreference
  $ErrorActionPreference = 'Continue'
  & git -C $repoRoot fetch --tags --quiet *> $null
  $fetchRc = $LASTEXITCODE
  $ErrorActionPreference = $eapFetch
  Remove-Item Env:GIT_TERMINAL_PROMPT -ErrorAction SilentlyContinue
  if ($fetchRc -ne 0) {
    Write-Warning 'git fetch --tags failed (offline?) - release notes use locally known tags only'
  }
  # Child process (not dot-sourced): release-notes.ps1 exits non-zero on
  # failure and its stderr must not terminate this script (EAP=Stop trap).
  $eapNotes = $ErrorActionPreference
  $ErrorActionPreference = 'Continue'
  & powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $PSScriptRoot 'release-notes.ps1') -Tag $Tag -Sha256 $hash -ArtifactName $msiName -OutFile $NotesFile
  $notesRc = $LASTEXITCODE
  $ErrorActionPreference = $eapNotes
  if ($notesRc -ne 0) { Write-Error "release-notes.ps1 failed with exit code $notesRc"; exit $notesRc }
}

# 4. create the release
# (PS 5.1: redirecting native stderr under $ErrorActionPreference='Stop'
#  turns gh's harmless "release not found" into a terminating error.)
$eap = $ErrorActionPreference
$ErrorActionPreference = 'Continue'
& gh release view $Tag --repo $Repo *> $null
$viewRc = $LASTEXITCODE
$ErrorActionPreference = $eap
if ($viewRc -eq 0) {
  Write-Error "release $Tag already exists - delete it first (gh release delete $Tag --repo $Repo --yes) or edit it"; exit 1
}

$ghArgs = @('release', 'create', $Tag,
  '--repo', $Repo,
  '--title', "Avro Keyboard for Windows $Version",
  '--notes-file', $NotesFile)
if (-not $Publish) { $ghArgs += '--draft' }
$ghArgs += @($msi, $shaFile)

Write-Host "gh $($ghArgs -join ' ')"
if ($DryRun) { Write-Host '(dry run - nothing uploaded)'; exit 0 }

& gh @ghArgs
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

if ($Publish) {
  Write-Host "Published: https://github.com/$Repo/releases/tag/$Tag"
} else {
  Write-Host "DRAFT created (visible to collaborators only). Verify assets + notes at"
  Write-Host "  https://github.com/$Repo/releases"
  Write-Host "then publish with:  gh release edit $Tag --repo $Repo --draft=false"
}

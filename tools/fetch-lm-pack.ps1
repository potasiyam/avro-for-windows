# Ensures data\lm holds a verified copy of the pinned LM pack so the MSI can
# bundle it (full installer, 2026-11-06). The blobs are NOT committed (43 MB
# binaries) - when absent or corrupt they are fetched from the lm-pack-v1
# release and sha256-verified against tools\lm-pack-v1.pin before unpacking.
# A present, pin-stamped, manifest-verified dir skips the download (offline
# builds work); a pin bump (lm-pack-v2) auto-refreshes local dev trees via
# the data\lm\.pin stamp instead of silently keeping old blobs.
# Usage: powershell -NoProfile -ExecutionPolicy Bypass -File tools\fetch-lm-pack.ps1
$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
$pinPath = Join-Path $PSScriptRoot 'lm-pack-v1.pin'
$lmDir = Join-Path $repo 'data\lm'
$files = 'unigram.fst', 'succ.fst', 'bigram.fst', 'manifest.txt', 'ATTRIBUTION.txt'

# manifest.txt lines are "blob <sha256> <size> <name>" (header lines skipped).
function Test-LmManifest([string]$dir) {
  foreach ($line in Get-Content (Join-Path $dir 'manifest.txt')) {
    if ($line -notmatch '^blob ([0-9a-f]{64}) (\d+) (.+)$') { continue }
    $path = Join-Path $dir $Matches[3]
    if (-not (Test-Path $path)) { return $false }
    if ((Get-Item $path).Length -ne [int64]$Matches[2]) { return $false }
    if ((Get-FileHash $path -Algorithm SHA256).Hash.ToLower() -ne $Matches[1]) { return $false }
  }
  return $true
}

$pinned = ((Get-Content $pinPath) -split '\s+')[0]
$stampPath = Join-Path $lmDir '.pin'
$stamp = $null
if (Test-Path $stampPath) { $stamp = ((Get-Content $stampPath) -split '\s+')[0] }
$complete = ($files | Where-Object { -not (Test-Path (Join-Path $lmDir $_)) }).Count -eq 0
if ($complete -and $stamp -eq $pinned -and (Test-LmManifest $lmDir)) {
  Write-Host 'LM pack present, pin-stamped and manifest-verified; download skipped.'
  exit 0
}
if ($complete -and $stamp -ne $pinned) {
  Write-Host "local data\lm stamp ($stamp) differs from pin ($pinned) - refreshing."
}

# Release assets need auth while the repo is private: gh CLI first
# (GITHUB_TOKEN works on CI, a logged-in gh works locally); anonymous
# Invoke-WebRequest remains the fallback once the repo goes public.
$zip = Join-Path $env:TEMP 'avro-lm-pack-full.zip'
$gh = Get-Command gh -ErrorAction SilentlyContinue
if ($gh) {
  $ghDir = Join-Path $env:TEMP 'avro-lm-pack-dl'
  if (Test-Path $ghDir) { Remove-Item $ghDir -Recurse -Force }
  & gh release download lm-pack-v1 --repo potasiyam/avro-for-windows -p lm-pack-full.zip -D $ghDir
  if ($LASTEXITCODE -ne 0) { Write-Error "gh release download failed (exit $LASTEXITCODE)"; exit 1 }
  Move-Item (Join-Path $ghDir 'lm-pack-full.zip') $zip -Force
} else {
  $url = 'https://github.com/potasiyam/avro-for-windows/releases/download/lm-pack-v1/lm-pack-full.zip'
  Write-Host "Fetching $url"
  [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor 3072 # TLS 1.2 (PS 5.1 default may lack it)
  Invoke-WebRequest -Uri $url -OutFile $zip
}
$got = (Get-FileHash $zip -Algorithm SHA256).Hash.ToLower()
if ($got -ne $pinned) {
  Write-Error "LM pack sha256 mismatch: got $got, pinned $pinned"; exit 1
}
try {
  Expand-Archive -Path $zip -DestinationPath $lmDir -Force
} catch {
  Write-Error "unpack failed ($($_.Exception.Message)) - a running TIP host may hold the blobs open; close TSF apps or rename data\lm aside and retry"; exit 1
}
if (-not (Test-LmManifest $lmDir)) {
  Write-Error 'unpacked LM pack failed manifest verification'; exit 1
}
Set-Content -Path $stampPath -Value $pinned -NoNewline
Write-Host 'LM pack fetched and verified.'

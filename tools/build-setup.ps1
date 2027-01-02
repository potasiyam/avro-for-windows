# Builds the Burn setup bundle (AvroKeyboardSetup-<version>.exe): chains the
# Windows App SDK runtime installer (downloaded on demand by the bundle; the
# pinned copy in data\runtime-installers is the bytes the binder hashes) and
# the slim MSI produced by build-msi.ps1. The MSI itself is NOT rebuilt here -
# run build-msi.ps1 first. The settings app is NativeAOT, so there is no
# .NET runtime to chain (#157).
# Compile-clean is not install-tested: the bundle still has to pass the live
# install legs tracked on #157 before it is published.
# Usage: powershell -NoProfile -ExecutionPolicy Bypass -File tools\build-setup.ps1 [-Arch arm64]
#   -Arch x64 (default) | arm64: picks the arm64 runtime installers and chains
#   the -arm64 MSI from build-msi.ps1 -Arch arm64. Output
#   AvroKeyboardSetup-<version>-arm64.exe.
param(
  [string]$Version = '',
  [ValidateSet('x64', 'arm64')][string]$Arch = 'x64'
)
# PS 5.1: native tools (wix) write warnings to stderr; with
# ErrorActionPreference=Stop those become terminating errors. Gate on
# explicit checks + exit codes instead (same discipline as test-all.ps1).
$ErrorActionPreference = 'Continue'
$repo = Split-Path -Parent $PSScriptRoot
if (-not $Version) {
  $ws = Get-Content (Join-Path $repo 'Cargo.toml') -Raw
  if ($ws -notmatch '(?ms)\[workspace\.package\][^\[]*?version\s*=\s*"([^"]+)"') {
    Write-Error 'cannot read [workspace.package].version from the root Cargo.toml'; exit 1
  }
  $Version = $Matches[1]
}
$suffix = if ($Arch -eq 'arm64') { '-arm64' } else { '' }
$winAppSdkRuntime = "windowsappruntimeinstall-$Arch.exe"
$msi = Join-Path $repo "target\release\AvroKeyboard-$Version$suffix.msi"
if (-not (Test-Path $msi)) { Write-Error "MSI missing: $msi - run build-msi.ps1 -Arch $Arch first"; exit 1 }

# The $suffix only binds the NAME to -Arch; a stale or hand-renamed MSI could
# still carry the other platform. Assert against the arch stamp sidecar the
# MSI's producer wrote at build time (see build-msi.ps1). Reading the MSI's
# own Template summary is NOT deterministic from PS 5.1 - the
# WindowsInstaller COM IDispatch answered identically-coded calls differently
# between -Command and -File sessions, and the msi.dll native API NREs under
# Add-Type in -File (both reproduced 2026-11-27) - so the artifact-read
# variant belongs in a machine-independent CI leg instead.
$archStamp = Join-Path $repo "target\release\AvroKeyboard-$Version$suffix.msi.arch"
if (-not (Test-Path $archStamp)) {
  Write-Error "missing arch stamp: '$archStamp' - the MSI predates the arch-stamp scheme or was moved without it; run build-msi.ps1 -Arch $Arch"
  exit 1
}
$stampedArch = (Get-Content $archStamp -Raw).Trim()
if ($stampedArch -ne $Arch) {
  Write-Error "arch mismatch: '$msi' was built -Arch $stampedArch but this bundle wants -Arch $Arch - rebuild with build-msi.ps1 -Arch $Arch"
  exit 1
}

# runtime installer: present + pin-verified (fetch if absent). Only THIS
# build's - the other architecture's is never downloaded for it.
& powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $PSScriptRoot 'fetch-runtime-installers.ps1') `
    -Names "$winAppSdkRuntime"
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

# The bundle source names each pinned installer a second time (SourceFile +
# DownloadUrl). Fail closed if it drifts from data\runtime-installers.pin,
# the supply-chain contract - the two must move together.
$wxs = Get-Content (Join-Path $repo 'crates\installer\wix\setup-bundle.wxs') -Raw
$pins = Get-Content (Join-Path $repo 'data\runtime-installers.pin') |
  Where-Object { $_ -and -not $_.StartsWith('#') }
# An empty pin file would make the loop below a silent no-op, and a short
# line would split into fewer parts - both fail closed here.
$pins = @($pins)
if (-not $pins.Count) {
  Write-Error 'data\runtime-installers.pin has no pin lines - refusing to build without the supply-chain pins'
  exit 1
}
foreach ($pin in $pins) {
  $parts = $pin.Trim() -split '\|'
  if ($parts.Count -ne 3 -or -not $parts[0] -or -not $parts[1] -or $parts[2] -notmatch '^[0-9a-fA-F]{64}$') {
    Write-Error "data\runtime-installers.pin: malformed line (expect name|url|sha256): $pin"
    exit 1
  }
}
# The bundle source builds the payload from a name plus a fixed official URL
# prefix, so for THIS build's installer the pin line must carry exactly that
# URL - otherwise the bundle would download from somewhere the pins never
# approved.
$expected = @(
  @{ Name = $winAppSdkRuntime; Url = "https://aka.ms/windowsappsdk/1.8/1.8.260921001/$winAppSdkRuntime"; Var = 'WinAppSdkRuntime' }
)
foreach ($e in $expected) {
  $hit = @($pins | Where-Object { ($_ -split '\|')[0] -eq $e.Name })
  if ($hit.Count -ne 1 -or (($hit[0] -split '\|')[1] -ne $e.Url)) {
    Write-Error "data\runtime-installers.pin: need exactly one line for $($e.Name) with url $($e.Url)"
    exit 1
  }
  $elt = '(?s)<ExePackagePayload\b[^>]*Name="\$\(var\.' + $e.Var + '\)"[^>]*>'
  $urlPat = 'DownloadUrl="' + [regex]::Escape($e.Url.Substring(0, $e.Url.Length - $e.Name.Length)) + '\$\(var\.' + $e.Var + '\)"'
  if ($wxs -notmatch $elt -or $Matches[0] -notmatch $urlPat) {
    Write-Error "setup-bundle.wxs: the ExePackagePayload for $($e.Var) does not download from the pinned URL"
    exit 1
  }
}

# #151/#159: the setup window icon is a hard launch dependency, not
# cosmetics. WixStdBA loads Window/@IconFile with LoadImage and aborts
# before any window if the file cannot be loaded (thmutil.cpp), and the
# WiX compiler cannot validate that runtime string against the BA payload
# name - so renaming the asset, the payload, or the theme value would
# compile clean and ship a setup.exe that dies on launch. Fail closed if
# the names drift apart (same discipline as the runtime pin above).
# Parsed as XML rather than raw-text regexes: a comment that mentions an
# attribute can neither satisfy nor trip the check, and the payload is
# matched by NAME instead of "first <Payload> in the file".
$wixDir = Join-Path $repo 'crates\installer\wix'
try { [xml]$bundleXml = $wxs } catch {
  Write-Error "setup-bundle.wxs is not well-formed XML: $($_.Exception.Message)"
  exit 1
}
$baNode = $bundleXml.SelectSingleNode("/*[local-name()='Wix']/*[local-name()='Bundle']/*[local-name()='BootstrapperApplication']")
$themeNode = if ($baNode) { $baNode.SelectSingleNode("*[local-name()='WixStandardBootstrapperApplication']") } else { $null }
$themeFile = if ($themeNode) { $themeNode.GetAttribute('ThemeFile') } else { $null }
$themePath = if ($themeFile) { Join-Path $wixDir $themeFile } else { $null }
if (-not $themePath -or -not (Test-Path $themePath)) {
  Write-Error "setup-bundle.wxs: ThemeFile '$themeFile' does not resolve under crates\installer\wix - refusing to build a bundle whose theme (and window icon) would be missing"
  exit 1
}
try { [xml]$themeXml = Get-Content $themePath -Raw } catch {
  Write-Error "$themeFile is not well-formed XML: $($_.Exception.Message)"
  exit 1
}
# Exactly one Window may carry the icon; two would make the chosen one luck.
$windowNodes = @($themeXml.SelectNodes("//*[local-name()='Window']") | Where-Object { $_.GetAttribute('IconFile') })
$windowIcon = if ($windowNodes.Count -eq 1) { $windowNodes[0].GetAttribute('IconFile') } else { $null }
# Scoped to the bootstrapper application: a same-named Payload elsewhere in
# the bundle could not satisfy the BA's window lookup. The Payload is a
# SIBLING of the theme element, not its child. (Assign into an array variable:
# an if-expression unrolls a one-element array back to the element, whose
# .Count is $null.)
$iconPayloads = @()
if ($baNode) { $iconPayloads = @($baNode.SelectNodes("*[local-name()='Payload']") | Where-Object { $_.GetAttribute('Name') -eq $windowIcon }) }
$bundleNode = $bundleXml.SelectSingleNode("/*[local-name()='Wix']/*[local-name()='Bundle']")
$sourceIcon = if ($bundleNode) { $bundleNode.GetAttribute('IconSourceFile') } else { $null }
$payloadSource = if ($iconPayloads.Count -eq 1) { $iconPayloads[0].GetAttribute('SourceFile') } else { $null }
if (-not $windowIcon -or -not $payloadSource -or -not $sourceIcon) {
  Write-Error "setup window icon drift: theme Window/@IconFile='$windowIcon' must name exactly one BA Payload with a SourceFile (found $($iconPayloads.Count) named payloads, SourceFile='$payloadSource') and Bundle/@IconSourceFile must be set (got '$sourceIcon') - WixStdBA aborts at launch if the icon file is missing"
  exit 1
}
# The bytes that ship are the ones the Payload EMBEDS (its SourceFile), not
# the name it is filed under: resolve all three and require the same file,
# so a payload pointing at a different avro-ink.ico in another directory
# cannot pass on the shared leaf name.
$payloadPath = [System.IO.Path]::GetFullPath((Join-Path $wixDir $payloadSource))
$sourcePath = [System.IO.Path]::GetFullPath((Join-Path $wixDir $sourceIcon))
$assetPath = [System.IO.Path]::GetFullPath((Join-Path $repo "assets\$windowIcon"))
# GetFullPath returns $null for a malformed name (under this script's
# ErrorActionPreference=Continue), and $null -eq $null is TRUE - so guard each
# path explicitly or all-malformed input would pass the equality. Raw values
# are shown alongside: an unresolved path would print as an empty string.
if (-not $payloadPath -or -not $sourcePath -or -not $assetPath -or -not ($payloadPath -eq $sourcePath -and $payloadPath -eq $assetPath)) {
  Write-Error "setup window icon drift: BA Payload SourceFile='$payloadSource' -> '$payloadPath', Bundle IconSourceFile='$sourceIcon' -> '$sourcePath', theme asset='$windowIcon' -> '$assetPath' must resolve to the same file"
  exit 1
}
if (-not (Test-Path $payloadPath)) {
  Write-Error "setup window icon asset missing: $payloadPath (named by theme IconFile, BA payload, and IconSourceFile)"
  exit 1
}
# Test-Path passes for a zero-byte file, but WixStdBA's LoadImage fails on it
# at launch - same launch abort as a missing icon. Get-Item can also return
# $null (file vanished between the checks) or a DIRECTORY named avro-ink.ico
# (DirectoryInfo.Length is $null, and $null -eq 0 is false): require a real
# file and a non-zero length.
$iconItem = Get-Item -LiteralPath $payloadPath -ErrorAction SilentlyContinue
if ($iconItem -isnot [System.IO.FileInfo] -or $iconItem.Length -eq 0) {
  Write-Error "setup window icon asset is missing, not a regular file, or empty (0 bytes): $payloadPath - WixStdBA's LoadImage fails unless it is a readable non-empty ico"
  exit 1
}

# license RTF: the MSI's WixUI_Minimal dialogs still use it (build-msi.ps1
# generates it); the bundle switched to LicenseUrl, so nothing here needs it.

# WiX is PINNED to 6.0.2 - the tool AND both extensions this source needs
# (same assert as build-msi.ps1; a standalone v7 earlier on PATH cannot load
# the pinned extensions).
$wix = $null
$wixPath = (Get-Command wix -ErrorAction SilentlyContinue).Source
if ($wixPath -and ((((& $wixPath --version 2>&1 | Out-String).Trim()) -split '\+')[0] -eq '6.0.2')) {
  $wix = $wixPath
} else {
  $known = Join-Path $env:USERPROFILE '.dotnet\tools\wix.exe'
  if ((Test-Path $known) -and ((((& $known --version 2>&1 | Out-String).Trim()) -split '\+')[0] -eq '6.0.2')) {
    $wix = $known
  }
}
if (-not $wix) {
  Write-Error "WiX 6.0.2 tool not found (PATH serves '$wixPath' - never v7, it needs the OSMF EULA). Install the pin: dotnet tool install --global wix --version 6.0.2"
  exit 1
}
# The standard bootstrapper application (bal: namespace) and util (still
# referenced by the bundle's namespace declaration). The id is the PLURAL
# BootstrapperApplications.
$extLines = @((& $wix extension list -g 2>&1 | Out-String) -split "`r?`n")
foreach ($ext in 'WixToolset.BootstrapperApplications.wixext', 'WixToolset.Util.wixext') {
  $found = @($extLines | Where-Object { $_ -match ([regex]::Escape($ext) + '\s+6\.0\.2(\s|$)') -and $_ -notmatch 'damaged|warning' })
  if (-not $found.Count) {
    Write-Error "WiX extension $ext 6.0.2 missing - install the pin: wix extension add -g $ext/6.0.2"
    exit 1
  }
}

Push-Location (Join-Path $repo 'crates\installer\wix')
try {
  # -arch: the bundle engine must match the MSI it chains (x64 or arm64).
  $out = "..\..\..\target\release\AvroKeyboardSetup-$Version$suffix.exe"
  & $wix build setup-bundle.wxs -o $out `
      -arch $Arch `
      -d "Version=$Version" `
      -d "WinAppSdkRuntime=$winAppSdkRuntime" `
      -d "MsiPath=../../../target/release/AvroKeyboard-$Version$suffix.msi" `
      -ext WixToolset.BootstrapperApplications.wixext/6.0.2 `
      -ext WixToolset.Util.wixext/6.0.2
  if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
} finally { Pop-Location }

if ($Arch -eq 'arm64') {
  Write-Host "NOTE: the arm64 bundle has NOT been install-tested on an ARM64 PC (#205) - do not publish it until the #157 install legs pass there."
}

if ($Version -notmatch '^\d+\.\d+\.\d+(\.\d+)?$') {
  Write-Host "NOTE: version '$Version' is a pre-release. The MSI ProductVersion is the shared base x.y.z (build-msi.ps1 passes it; MajorUpgrade AllowSameVersionUpgrades replaces an installed build of the same base). This script builds the BUNDLE only; Burn orders bundles by the full version including the label (0.0.1 > 0.0.1-beta.1 > 0.0.1-alpha.N), so a newer pre-release or the stable release upgrades an installed pre-release - only the reverse is a downgrade, which Burn refuses (#49, WiX 6.0.2)."
}

Get-Item (Join-Path $repo "target\release\AvroKeyboardSetup-$Version$suffix.exe") | Format-Table Name, LastWriteTimeUtc, Length
# The binder hard-links every non-embedded payload beside the bundle (WiX lays
# out loose payloads so the output folder runs without downloading) - hence
# the one runtime installer link in target\release (one per arch since #157).
Write-Host 'ship the setup exe BY ITSELF: it downloads the Windows App SDK runtime installer from its official URL and verifies it against the hash the binder embedded'
Write-Host 'bundle built - test: install on a machine WITHOUT the Windows App SDK 1.8 runtime (or a clean VM), then launch AvroKeyboardConfig.exe from Program Files\Avro Keyboard\config as a standard user'

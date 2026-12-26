# Release payloads + MSI (AvroKeyboard-<version>.msi; the version defaults to
# the single source of truth: [workspace.package].version in the root
# Cargo.toml — override with -Version x.y.z).
# Ships: the TSF text service DLL, the always-on tray host, dictionary data,
# the bundled LM pack (fetched + sha256-verified by fetch-lm-pack.ps1), the
# two bundled fonts, and the WinUI settings app (NativeAOT publish: a native
# exe that needs no .NET runtime; the WindowsAppSDK runtime installs as a
# chain package in the Burn setup bundle; this MSI carries only the app).
# Usage: powershell -NoProfile -ExecutionPolicy Bypass -File tools\build-msi.ps1 [-Arch arm64]
#   -Arch x64 (default) | arm64. arm64 cross-builds on an x64 PC: it needs the
#   Rust target (rustup target add aarch64-pc-windows-msvc) and the MSVC ARM64
#   build tools. Output: AvroKeyboard-<version>-arm64.msi.
param(
  [string]$Version = '',
  [ValidateSet('x64', 'arm64')][string]$Arch = 'x64'
)
$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
# x64 keeps the plain host layout (target\release); arm64 is a cross-build
# and cargo puts it under target\<triple>\release.
$machine = if ($Arch -eq 'arm64') { 0xAA64 } else { 0x8664 }
# Typed string[]: a bare `if { @('x') } else { @() }` unrolls a ONE-element
# array to a scalar, and splatting a scalar string passes its CHARACTERS.
[string[]]$cargoTarget = @(); [string[]]$dotnetArch = @()
if ($Arch -eq 'arm64') {
  $cargoTarget += @('--target', 'aarch64-pc-windows-msvc')
  $dotnetArch += '-p:PlatformTarget=ARM64'
}
$binDir = if ($Arch -eq 'arm64') { Join-Path $repo 'target\aarch64-pc-windows-msvc\release' } else { Join-Path $repo 'target\release' }
$binDir = $binDir.Replace('\', '/')
# The csproj hard-codes x64; -r already overrides the runtime identifier, the
# platform target needs its own switch.
$suffix = if ($Arch -eq 'arm64') { '-arm64' } else { '' }

function Assert-PeArch([string]$Path, [int]$Expected, [string]$What) {
  # PE header: e_lfanew at 0x3c, Machine (2 bytes) 4 bytes into the signature.
  $fs = [IO.File]::OpenRead($Path)
  try {
    $br = New-Object IO.BinaryReader($fs)
    $fs.Position = 0x3c
    $off = $br.ReadInt32()
    $fs.Position = $off + 4
    $got = $br.ReadUInt16()
  } finally { $fs.Dispose() }
  if ($got -ne $Expected) {
    Write-Error ("{0}: wrong architecture (PE machine 0x{1:X4}, expected 0x{2:X4} for {3})" -f $What, $got, $Expected, $Arch)
    exit 1
  }
  Write-Host ("arch OK ({0}): {1}" -f $Arch, $What)
}
if (-not $Version) {
  $ws = Get-Content (Join-Path $repo 'Cargo.toml') -Raw
  if ($ws -notmatch '(?ms)\[workspace\.package\][^\[]*?version\s*=\s*"([^"]+)"') {
    Write-Error 'cannot read [workspace.package].version from the root Cargo.toml'; exit 1
  }
  $Version = $Matches[1]
}
$msiOut = "../../../target/release/AvroKeyboard-$Version$suffix.msi"
# MSI ProductVersion is numeric X.Y.Z only: a pre-release suffix is invalid
# (WIX1148) and Windows Installer's comparison of it is undefined - while the
# upgrade logic needs every pre-release of one base to carry the SAME
# ProductVersion (MajorUpgrade AllowSameVersionUpgrades). Same split as
# release.yml: wix gets the base; the file name and the config PE's About
# version keep the full tag version.
$baseVersion = $Version -replace '-.*$', ''
if ($baseVersion -notmatch '^\d+\.\d+\.\d+$') {
  Write-Error "version '$Version' has no numeric X.Y.Z base for the MSI ProductVersion"; exit 1
}
$cargo = "$env:USERPROFILE\.cargo\bin\cargo.exe"
if (-not (Test-Path $cargo)) { $cargo = 'cargo' }
# WiX is PINNED to 6.0.2 — v7 needs an OSMF EULA acceptance (WIX7015) and
# `wix extension add` otherwise fetches the newest extension the v6 CLI
# cannot load (WIX6101). Hard assert, fail loudly on anything else.
$wix = (Get-Command wix -ErrorAction Stop).Source
# `wix --version` carries a build suffix (6.0.2+b8977d6) — compare the base.
$wixVer = (& $wix --version | Out-String).Trim()
if (($wixVer -split '\+')[0] -ne '6.0.2') {
  # A dev box may have another WiX earlier on PATH (e.g. the standalone v7
  # install in Program Files) shadowing the pinned dotnet tool — probe the
  # dotnet tools dir before giving up. This covers only the default
  # global-tools layout (%USERPROFILE%\.dotnet\tools); DOTNET_CLI_HOME or
  # -tool-path installs live elsewhere - the Write-Error below names the
  # install command.
  $alt = Join-Path $env:USERPROFILE '.dotnet\tools\wix.exe'
  if ((Test-Path $alt) -and ((((& $alt --version | Out-String).Trim()) -split '\+')[0] -eq '6.0.2')) {
    $wix = $alt
  } else {
    # NOTE: ASCII only inside strings — this file is UTF-8 without BOM, and
    # PowerShell 5.1 reads it as cp1252, where an em-dash decodes to a RIGHT
    # smart quote (U+201D) that the lexer treats as a string delimiter, so
    # the string closes early and the FILE FAILS TO PARSE. Keep messages ASCII.
    Write-Error "WiX pinned to 6.0.2 but PATH serves '$wixVer' ($wix) - install the pin: dotnet tool install --global wix --version 6.0.2"
    exit 1
  }
}

# --- payloads -----------------------------------------------------------------
# Committed in-repo (provenance + licenses: data\README.md) so CI and any
# clone can build the MSI. Fail loudly if any is missing — a clone without
# them is broken, not something to paper over.
foreach ($f in @(
    'autodict.dct', 'Database.db3',
    'fonts\kalpurush.ttf', 'fonts\Kalpurush-OFL.txt',
    'fonts\Siyamrupali.ttf', 'fonts\SiyamRupali-gpl.txt'
  )) {
  if (-not (Test-Path (Join-Path $repo "data\$f"))) {
    Write-Error "missing committed payload data\$f"; exit 1
  }
}

# --- LM pack (bundled in the MSI since 2026-11-06; full installer) --------------
# 43 MB binaries, not committed: fetch-lm-pack.ps1 downloads the pinned
# lm-pack-v1 zip when data\lm is absent/corrupt and verifies the pinned
# sha256 + the pack manifest. Fails closed (see tools\lm-pack-v1.pin).
& powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $PSScriptRoot 'fetch-lm-pack.ps1')
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

# --- release payloads -----------------------------------------------------------
# A host running FROM THIS CHECKOUT's target\ locks its own exe image - and
# only that one can block the link step. Kill it before linking; the installed
# tray host (Program Files) or one built in another worktree is left running.
$targetDir = (Join-Path $repo 'target') + '\'
Get-Process AvroKeyboardHost -ErrorAction SilentlyContinue | ForEach-Object {
  $path = $null
  try { $path = $_.Path } catch { $path = $null }  # unreadable (elevated) image: not ours to judge
  if ($path -and $path.StartsWith($targetDir, [StringComparison]::OrdinalIgnoreCase)) {
    # SilentlyContinue: the process may exit between Get-Process and here;
    # under ErrorActionPreference=Stop that would abort the build.
    Stop-Process -Id $_.Id -Force -ErrorAction SilentlyContinue
  }
}
$env:AVRO_FULL_VERSION = $Version
& $cargo build --release @cargoTarget -p avro-keyboard -p avro-keyboard-host -p parser-capi -p avro-keyboard-installer
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
# A wrong-architecture payload fails SILENTLY on ARM64 (the TIP DLL just
# never loads into native apps) - so read the PE machine field, not the exit code.
# avro_installer_ca.dll is msiexec's CA DLL (VerifyInstallDir): a wrong-arch
# one fails EVERY install with 1723, so it is asserted like the other PEs.
foreach ($pe in 'AvroKeyboard.dll', 'AvroKeyboardHost.exe', 'avro_installer_ca.dll') {
  Assert-PeArch (Join-Path $binDir $pe) $machine "cargo output $pe"
}

# --- EULA + third-party notices (regenerated per build so they cannot
# --- drift; both fail closed on encoding/claims errors). The EULA
# --- RTF comes from gen-license-rtf.ps1 (LICENSE.md is the single source;
# --- the old hand-made RTF claimed a GPL font exception that does not
# --- exist). .NET encoding inside; ASCII-safe output.
& powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $PSScriptRoot 'gen-license-rtf.ps1')
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
& (Join-Path $PSScriptRoot 'make-notices.ps1')
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

# --- WinUI settings app (NativeAOT) ---------------------------------------------
# `dotnet publish` compiles the app to a native exe (PublishAot in the csproj;
# a plain `dotnet build` stays a normal managed build for dev work). No
# WinAppSDK payload - that installs as a chain package in the Burn setup
# bundle - and no .NET runtime: a NativeAOT app does not use one (#157).
# The output is harvested into a generated ComponentGroup fragment. The
# per-user dotnet SDK is preferred (same resolution as build-winui.ps1).
# net10.0 app: a per-user dotnet that lacks a .NET 10+ SDK must not shadow a
# newer SDK on PATH (it fails at restore with NETSDK1045).
$dotnet = "$env:LOCALAPPDATA\Microsoft\dotnet\dotnet.exe"
if (Test-Path $dotnet) {
  $dotnetMajor = (& $dotnet --list-sdks 2>$null | Where-Object { $_ -match '^\d+\.' } | ForEach-Object { [int](($_ -split '\.')[0]) } | Measure-Object -Maximum).Maximum
  if ($dotnetMajor -lt 10) { $dotnet = 'dotnet' }
} else { $dotnet = 'dotnet' }
$publishDir = Join-Path $repo 'crates\config-winui\publish-slim'
# dotnet publish -o does NOT clean the target dir, and the harvest below takes
# every file left in it: after an x64 run, stale x64 payloads could ride into
# an -Arch arm64 MSI. Start each publish from an empty dir.
if (Test-Path $publishDir) { Remove-Item $publishDir -Recurse -Force }
# #134: the config app is the third shipped PE - stamp its FileVersion with
# the same full version the Rust PEs now get via AVRO_FULL_VERSION (set above).
# No SelfContained switch: PublishAot (set in the csproj) always produces a
# self-contained native exe, so passing it would only be misleading. The
# WinAppSDK switch IS needed: without it the publish would carry the runtime.
& $dotnet publish (Join-Path $repo 'crates\config-winui\AvroKeyboardConfig.csproj') `
    -c Release -r "win-$Arch" -o $publishDir `
    -p:WindowsAppSDKSelfContained=false -p:AvroVersion=$Version @dotnetArch
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
Assert-PeArch (Join-Path $publishDir 'AvroKeyboardConfig.exe') $machine 'published AvroKeyboardConfig.exe'
# The settings app P/Invokes parser_capi.dll from beside its exe
# (Core/ParserEngine.cs CandidatePaths) but the MSI only ships what is in the
# publish dir - so copy the Rust cdylib in. Fail loudly: a publish without the
# shim installs an app whose live phonetic conversion degrades to "engine
# offline" with no build error.
$shim = Join-Path $binDir 'parser_capi.dll'
if (-not (Test-Path $shim)) {
  Write-Error "parser_capi.dll missing from $binDir - the parser-capi cdylib was not built"
  exit 1
}
Copy-Item $shim (Join-Path $publishDir 'parser_capi.dll') -Force
# The shim is P/Invoked by the settings app: a wrong-arch copy fails silently
# at runtime ("engine offline"), so assert it like the other shipped PEs.
Assert-PeArch (Join-Path $publishDir 'parser_capi.dll') $machine 'shipped parser_capi.dll'
Write-Host "shipped parser-capi shim: $shim -> $publishDir"
# NativeAOT proof, not an assumption: a managed app would ship
# AvroKeyboardConfig.dll + .deps.json and then need the .NET runtime the
# bundle no longer installs. A silent fallback to a managed publish would
# only surface as "app does not start" on a user's PC.
foreach ($managed in 'AvroKeyboardConfig.dll', 'AvroKeyboardConfig.deps.json') {
  if (Test-Path (Join-Path $publishDir $managed)) {
    Write-Error "publish output contains $managed - the settings app was published as a MANAGED app (NativeAOT did not run); it would need the .NET runtime the bundle no longer installs"
    exit 1
  }
}
Write-Host 'native OK: publish output has no managed assembly (NativeAOT)'
& powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $PSScriptRoot 'harvest-config.ps1') `
    -PublishDir $publishDir `
    -OutFile (Join-Path $repo 'crates\installer\wix\ConfigApp.wxs')
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

# --- MSI -----------------------------------------------------------------------

Push-Location (Join-Path $repo 'crates\installer\wix')
try {
  & $wix build main.wxs ConfigApp.wxs -o $msiOut `
      -arch $Arch -ext WixToolset.UI.wixext -ext WixToolset.Util.wixext -pdbtype none `
      -d "Version=$baseVersion" -d "ConfigPublishDir=$publishDir" -d "BinDir=$binDir"
  if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
} finally { Pop-Location }

$msi = Join-Path $repo "target\release\AvroKeyboard-$Version$suffix.msi"
Get-Item $msi | Format-Table Name, LastWriteTimeUtc, Length

# Arch stamp sidecar: the bundle gate in build-setup.ps1 asserts the chained
# MSI's platform against THIS file, because reading the MSI's own Template
# summary is not deterministic from PS 5.1 (see build-setup.ps1). The producer
# of the artifact declares the platform it just built, next to the artifact.
Set-Content -Path (Join-Path $repo "target\release\AvroKeyboard-$Version$suffix.msi.arch") -Value $Arch -Encoding Ascii

Write-Host 'install/uninstall needs elevation AND the classic Avro 5.6 app OFF (see AGENTS.md); run msiecid from the user''s admin console with Start-Process -Wait'

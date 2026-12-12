# Single local build entry point (issue #109): preflight the prerequisites
# FIRST with clear, copy-pasteable fixes, then run the EXISTING build scripts.
# No build logic is duplicated here: build-msi.ps1 already runs, in order:
#   cargo build --release -p avro-keyboard -p avro-keyboard-host
#   tools\fetch-lm-pack.ps1, tools\gen-license-rtf.ps1, tools\make-notices.ps1
#   dotnet publish ... -p:WindowsAppSDKSelfContained=false
#   tools\harvest-config.ps1 -PublishDir ... -OutFile ...\wix\ConfigApp.wxs
#   wix build main.wxs ConfigApp.wxs -d "Version=..." -d "ConfigPublishDir=..."
# build-winui.ps1 then builds the settings app for development. Tests are NOT
# run here (that is test-all.ps1's job); a reminder is printed instead.
# Usage: powershell -NoProfile -ExecutionPolicy Bypass -File tools\build-all.ps1 [-SkipTests]
param([switch]$SkipTests)

# PS 5.1: native tools (notably `wix extension list`) write warnings to stderr;
# with ErrorActionPreference=Stop those become terminating errors. Gate on
# explicit checks + exit codes instead (same discipline as test-all.ps1).
$ErrorActionPreference = 'Continue'
$repo = Split-Path -Parent $PSScriptRoot
$problems = @()

function Need([string]$what, [string]$how) {
  $script:problems += "  - $what`n      FIX: $how"
}

function Fail([string]$msg) {
  Write-Host ''
  Write-Host "BUILD FAILED: $msg"
  exit 1
}

Write-Host '== preflight: prerequisites (issue #109) =='

# 1. rustup + the exact toolchain pinned in rust-toolchain.toml. A non-rustup
#    cargo silently ignores the pin, so require the rustup shim explicitly.
$tcFile = Join-Path $repo 'rust-toolchain.toml'
if (-not (Test-Path $tcFile)) { Fail "missing $tcFile" }
$pin = (Select-String -Path $tcFile -Pattern '^\s*channel\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
if (-not $pin) { Fail 'cannot read channel from rust-toolchain.toml' }
$rustup = (Get-Command rustup -ErrorAction SilentlyContinue).Source
if (-not $rustup) { $rustup = Join-Path $env:USERPROFILE '.cargo\bin\rustup.exe' }
if (-not (Test-Path $rustup)) {
  Need "rustup not found (it auto-installs the pinned $pin toolchain)" 'install rustup: https://rustup.rs'
} else {
  $list = (& $rustup toolchain list 2>&1 | Out-String)
  if ($list -notmatch [regex]::Escape($pin)) {
    Need "pinned Rust toolchain $pin not installed" "rustup toolchain install $pin"
  }
  $cargoSrc = (Get-Command cargo -ErrorAction SilentlyContinue).Source
  if (-not $cargoSrc -or $cargoSrc -notmatch '\.cargo\\bin\\cargo\.exe$') {
    Need "cargo is not the rustup shim ($cargoSrc) - it would ignore the $pin pin" 'use the rustup shim at %USERPROFILE%\.cargo\bin\cargo.exe'
  }
}

# 2. WiX 6.0.2 tool. PATH may be shadowed by a standalone WiX 7 install (its
#    OSMF EULA is a legal acceptance the build must not depend on), so mirror
#    build-msi.ps1's fallback to the pinned dotnet global tool location.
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
  Need 'WiX 6.0.2 tool not found (never v7 - it needs the OSMF EULA)' 'dotnet tool install --global wix --version 6.0.2'
} else {
  Write-Host "  wix: $wix"
  # 3. The UI and Util extensions must carry the SAME pin. Check under the
  #    RESOLVED wix: the v7 binary reports the 6.0.2 extension as (damaged)
  #    and WIX6101.
  $ext = (& $wix extension list -g 2>&1 | Out-String)
  foreach ($name in 'WixToolset.UI.wixext', 'WixToolset.Util.wixext') {
    $found = @($ext -split "`r?`n" | Where-Object { $_ -match ([regex]::Escape($name) + '\s+6\.0\.2') })
    if (-not @($found | Where-Object { $_ -notmatch 'damaged' }).Count) {
      Need "$name 6.0.2 missing or damaged" "wix extension add -g $name/6.0.2"
    }
  }
}

# 4. .NET 10 SDK. The settings app targets net10.0. Prefer the per-user install
#    only when it has a .NET 10+ SDK, else PATH (the child scripts resolve
#    dotnet the same way). A runtime-only system dotnet must not pass: it
#    sails past a path probe and dies later at restore.
$dotnetUser = Join-Path $env:LOCALAPPDATA 'Microsoft\dotnet\dotnet.exe'
$dotnet = $null
if (Test-Path $dotnetUser) {
  $userMajor = (& $dotnetUser --list-sdks 2>$null | Where-Object { $_ -match '^\d+\.' } | ForEach-Object { [int](($_ -split '\.')[0]) } | Measure-Object -Maximum).Maximum
  if ($userMajor -ge 10) { $dotnet = $dotnetUser }
}
if (-not $dotnet) {
  $sysDotnet = (Get-Command dotnet -ErrorAction SilentlyContinue).Source
  if ($sysDotnet) { $dotnet = $sysDotnet }
}
if (-not $dotnet) {
  Need '.NET 10 SDK not found' 'install the .NET 10 SDK: https://dotnet.microsoft.com/download/dotnet/10.0'
} else {
  $sdks = (& $dotnet --list-sdks 2>&1 | Out-String)
  # Same "10 or newer" rule as the per-user guard above: an SDK 11 can target
  # net10.0, and "No SDKs were found." must fall through to the Need below
  # instead of throwing on [int] conversion.
  $sdkMajor = ($sdks -split "`r?`n" | Where-Object { $_ -match '^\d+\.' } | ForEach-Object { [int](($_ -split '\.')[0]) } | Measure-Object -Maximum).Maximum
  if ($sdkMajor -lt 10) {
    Need "no .NET 10+ SDK in $dotnet (a runtime-only install fails at restore)" 'install the .NET 10 SDK: https://dotnet.microsoft.com/download/dotnet/10.0'
  } else {
    Write-Host "  dotnet SDK: $dotnet"
  }
}

# 5. rc.exe (Windows SDK resource compiler) - cargo's PE resource stamping
#    needs it on PATH; a missing rc.exe fails deep inside the release build.
$rc = (Get-Command rc -ErrorAction SilentlyContinue).Source
if (-not $rc) {
  $kits = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\bin'
  if (Test-Path $kits) {
    $rc = (Get-ChildItem $kits -Recurse -Filter rc.exe -ErrorAction SilentlyContinue |
      Where-Object { $_.FullName -match '\\(x64|x86)\\' } | Select-Object -First 1).FullName
  }
}
if (-not $rc) {
  Need 'rc.exe (Windows SDK resource compiler) not found on PATH' 'install the Windows SDK via Visual Studio "Desktop development with C++"'
} else {
  Write-Host "  rc.exe: $rc"
}

if ($problems.Count -gt 0) {
  Write-Host ''
  Write-Host 'Fix these before building (nothing was run):'
  $problems | ForEach-Object { Write-Host $_ }
  Write-Host ''
  Fail 'preflight found missing prerequisites'
}
Write-Host 'preflight: PASS'

# Version for the final artifact summary (build-msi.ps1 resolves the same way).
$ws = Get-Content (Join-Path $repo 'Cargo.toml') -Raw
if ($ws -notmatch '(?ms)\[workspace\.package\][^\[]*?version\s*=\s*"([^"]+)"') { Fail 'cannot read workspace version from Cargo.toml' }
$version = $Matches[1]

Write-Host ''
Write-Host '== build: existing scripts (no logic duplicated here) =='
Write-Host '  1/2 tools\build-msi.ps1  (release PEs, LM pack, notices, publish, harvest, MSI)'
& powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $PSScriptRoot 'build-msi.ps1')
if ($LASTEXITCODE -ne 0) { Fail "build-msi.ps1 failed (exit $LASTEXITCODE)" }

Write-Host '  2/2 tools\build-winui.ps1  (WinUI settings app dev build)'
& powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $PSScriptRoot 'build-winui.ps1')
if ($LASTEXITCODE -ne 0) { Fail "build-winui.ps1 failed (exit $LASTEXITCODE)" }

Write-Host ''
Write-Host '== artifacts =='
$artifacts = @(
  (Join-Path $repo 'target\release\AvroKeyboard.dll'),
  (Join-Path $repo 'target\release\AvroKeyboardHost.exe'),
  (Join-Path $repo "target\release\AvroKeyboard-$version.msi"),
  (Join-Path $repo 'crates\config-winui\bin\Debug\net10.0-windows10.0.19041.0\win-x64\AvroKeyboardConfig.exe')
)
foreach ($a in $artifacts) {
  if (Test-Path $a) {
    $i = Get-Item $a
    Write-Host ("  {0}  ({1} bytes)" -f $i.FullName, $i.Length)
  } else {
    Write-Host "  MISSING: $a"
  }
}

if (-not $SkipTests) {
  Write-Host ''
  Write-Host 'Tests are a separate gate (not run by build-all.ps1):'
  Write-Host '  powershell -NoProfile -ExecutionPolicy Bypass -File tools\test-all.ps1'
  Write-Host '  powershell -NoProfile -ExecutionPolicy Bypass -File tools\quality-gates.ps1'
}
Write-Host ''
Write-Host 'build-all: PASS'
exit 0

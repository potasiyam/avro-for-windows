# Fast unit-test tiers: the parser engine, the settings backend library, the
# TSF service crate, and the WinUI app's Core library. (Interactive suites —
# test-host-tray.ps1, uia-qa.ps1 — launch real apps and toggle real settings;
# run separately.)
# Usage: powershell -NoProfile -ExecutionPolicy Bypass -File tools\test-all.ps1
# NOTE: no 2>&1 anywhere — under PS 5.1 + ErrorActionPreference=Stop, native
# stderr lines (cargo's compile progress) become terminating errors.
$repo = Split-Path -Parent $PSScriptRoot
$cargo = "$env:USERPROFILE\.cargo\bin\cargo.exe"
if (-not (Test-Path $cargo)) { $cargo = 'cargo' }
# net10.0 app: a per-user dotnet that lacks a .NET 10+ SDK must not shadow a
# newer SDK on PATH (it fails at restore with NETSDK1045).
$dotnet = "$env:LOCALAPPDATA\Microsoft\dotnet\dotnet.exe"
if (Test-Path $dotnet) {
  $dotnetMajor = (& $dotnet --list-sdks 2>$null | Where-Object { $_ -match '^\d+\.' } | ForEach-Object { [int](($_ -split '\.')[0]) } | Measure-Object -Maximum).Maximum
  if ($dotnetMajor -lt 10) { $dotnet = 'dotnet' }
} else { $dotnet = 'dotnet' }

Set-Location $repo

Write-Host '== parser =='
& $cargo test -p avro-keyboard-parser | Select-String 'test result'
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host '== config backend lib =='
& $cargo test -p avro-keyboard-config | Select-String 'test result'
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

# #167: the tsf crate was invisible to this gate — tsf-only PRs (#163/#164/#165)
# merged with their suites run ad-hoc. Fast tier now covers it like the others.
Write-Host '== tsf (avro-keyboard) =='
& $cargo test -p avro-keyboard | Select-String 'test result'
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host '== WinUI Core =='
& $dotnet test (Join-Path $repo 'crates\config-winui\Tests\AvroKeyboardConfig.Core.Tests.csproj') -v q |
  Select-Object -Last 1
exit $LASTEXITCODE

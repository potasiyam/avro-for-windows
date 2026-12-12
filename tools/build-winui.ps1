# Dev build for the WinUI settings app (crates/config-winui). Kills an
# AvroKeyboardConfig.exe running from THIS checkout's build output first — a
# running exe image locks the build output, leaving a stale exe on disk. The
# installed app (Program Files) is left running.
# Usage: powershell -NoProfile -ExecutionPolicy Bypass -File tools\build-winui.ps1 [-v q]
$ErrorActionPreference = 'Stop'
$here = Join-Path (Split-Path -Parent $PSScriptRoot) 'crates\config-winui'
# net10.0 app: a per-user dotnet that lacks a .NET 10+ SDK must not shadow a
# newer SDK on PATH (it fails at restore with NETSDK1045).
$dotnet = "$env:LOCALAPPDATA\Microsoft\dotnet\dotnet.exe"
if (Test-Path $dotnet) {
  $dotnetMajor = (& $dotnet --list-sdks 2>$null | Where-Object { $_ -match '^\d+\.' } | ForEach-Object { [int](($_ -split '\.')[0]) } | Measure-Object -Maximum).Maximum
  if ($dotnetMajor -lt 10) { $dotnet = 'dotnet' }
} else { $dotnet = 'dotnet' }

$appDir = $here + '\'
$killed = 0
Get-Process AvroKeyboardConfig -ErrorAction SilentlyContinue | ForEach-Object {
  $path = $null
  try { $path = $_.Path } catch { $path = $null }  # unreadable (elevated) image: not ours to judge
  if ($path -and $path.StartsWith($appDir, [StringComparison]::OrdinalIgnoreCase)) {
    # SilentlyContinue: the process may exit between Get-Process and here;
    # under ErrorActionPreference=Stop that would abort the build.
    Stop-Process -Id $_.Id -Force -ErrorAction SilentlyContinue
    $killed++
  }
}
if ($killed) {
  Write-Host "killed $killed running AvroKeyboardConfig.exe from this checkout (it was holding the build output)"
}

& $dotnet build (Join-Path $here 'AvroKeyboardConfig.sln') @args
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$exe = Join-Path $here 'bin\Debug\net10.0-windows10.0.19041.0\win-x64\AvroKeyboardConfig.exe'
Get-Item $exe | Format-Table Name, LastWriteTimeUtc, Length
Write-Host 'run with: --selftest | --page=<home|typing|dictionary|language|playground> | --theme=light|dark'

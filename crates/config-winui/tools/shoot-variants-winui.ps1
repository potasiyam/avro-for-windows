# Capture LIGHT-THEME and NARROW-window variants of the C# prototype.
# Complements shoot-config-winui.ps1 (5 pages, dark) — same PrintWindow
# technique; narrow shots MoveWindow to force the adaptive pane.
# Usage: powershell -NoProfile -ExecutionPolicy Bypass -File tools\shoot-variants-winui.ps1
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System;
using System.Runtime.InteropServices;
public class WinVr {
  [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr ctx);
  [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr h, int attr, out RECT r, int cb);
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr hdc, uint flags);
  [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr h, int x, int y, int w, int hh, bool repaint);
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
}
"@
[void][WinVr]::SetProcessDpiAwarenessContext([IntPtr](-4))

$root = Split-Path -Parent $PSScriptRoot
$repo = Split-Path -Parent (Split-Path -Parent $root)
$exe = Join-Path $repo 'crates\config-winui\bin\Debug\net10.0-windows10.0.19041.0\win-x64\AvroKeyboardConfig.exe'
$outdir = Join-Path $repo 'docs\archive\mockups-design\cs-proto'
New-Item -ItemType Directory -Force -Path $outdir | Out-Null

function ShootVar($page, $theme, $wPhys, $out) {
  $args = "--page=$page"
  if ($theme) { $args = "$args --theme=$theme" }
  $p = Start-Process -FilePath $exe -ArgumentList $args -PassThru
  try {
    $h = [IntPtr]::Zero
    foreach ($wait in @(1500, 1500, 1500)) {
      Start-Sleep -Milliseconds $wait
      $p.Refresh()
      if ($p.HasExited) { throw "app exited during $page/$theme" }
      if ($p.MainWindowHandle -ne [IntPtr]::Zero) { $h = $p.MainWindowHandle; break }
    }
    if ($h -eq [IntPtr]::Zero) { throw "no window handle for $page/$theme" }
    Start-Sleep -Milliseconds 2500
    $r = New-Object WinVr+RECT
    if ($wPhys -gt 0) {
      [void][WinVr]::DwmGetWindowAttribute($h, 9, [ref]$r, 16)
      [void][WinVr]::MoveWindow($h, $r.L, $r.T, $wPhys, $r.B - $r.T, $true)
      Start-Sleep -Milliseconds 1200
    }
    [void][WinVr]::DwmGetWindowAttribute($h, 9, [ref]$r, 16)
    $w = $r.R - $r.L; $hgt = $r.B - $r.T
    $bmp = New-Object System.Drawing.Bitmap($w, $hgt)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $hdc = $g.GetHdc()
    $ok = [WinVr]::PrintWindow($h, $hdc, 2)
    $g.ReleaseHdc($hdc)
    if (-not $ok) { throw "PrintWindow failed for $page/$theme" }
    $bmp.Save($out, [System.Drawing.Imaging.ImageFormat]::Png)
    $g.Dispose(); $bmp.Dispose()
    Write-Host "captured $out ($w x $hgt)"
  } finally {
    if (-not $p.HasExited) { Stop-Process -Id $p.Id -Force }
  }
  Start-Sleep -Milliseconds 400
}

ShootVar 'home'       'light' 0   (Join-Path $outdir 'home-light.png')
ShootVar 'typing'     'light' 0   (Join-Path $outdir 'typing-light.png')
ShootVar 'home'       $null   640 (Join-Path $outdir 'home-narrow.png')
ShootVar 'home'       $null   500 (Join-Path $outdir 'home-minimal.png')
ShootVar 'typing'     $null   500 (Join-Path $outdir 'typing-narrow.png')
Write-Host 'done'

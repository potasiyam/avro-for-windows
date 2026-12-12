# Capture pages at MULTIPLE window widths (layout-breakage sweep).
# Usage: powershell -NoProfile -ExecutionPolicy Bypass -File tools\shoot-sizes-winui.ps1
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System;
using System.Runtime.InteropServices;
public class WinSz {
  [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr ctx);
  [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr h, int attr, out RECT r, int cb);
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr hdc, uint flags);
  [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr h, int x, int y, int w, int hh, bool repaint);
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
}
"@
[void][WinSz]::SetProcessDpiAwarenessContext([IntPtr](-4))

$root = Split-Path -Parent $PSScriptRoot
$repo = Split-Path -Parent (Split-Path -Parent $root)
$exe = Join-Path $repo 'crates\config-winui\bin\Debug\net10.0-windows10.0.19041.0\win-x64\AvroKeyboardConfig.exe'
$outdir = Join-Path $repo 'docs\archive\mockups-design\cs-proto'
New-Item -ItemType Directory -Force -Path $outdir | Out-Null

function ShootSize($page, $wPhys, $out) {
  $p = Start-Process -FilePath $exe -ArgumentList "--page=$page" -PassThru
  try {
    $h = [IntPtr]::Zero
    foreach ($wait in @(1500, 1500, 1500)) {
      Start-Sleep -Milliseconds $wait
      $p.Refresh()
      if ($p.HasExited) { throw "app exited during $page" }
      if ($p.MainWindowHandle -ne [IntPtr]::Zero) { $h = $p.MainWindowHandle; break }
    }
    if ($h -eq [IntPtr]::Zero) { throw "no window handle for $page" }
    Start-Sleep -Milliseconds 2000
    # Resize to the sweep width (physical px; app is per-monitor-aware, 100% scale).
    $r = New-Object WinSz+RECT
    [void][WinSz]::DwmGetWindowAttribute($h, 9, [ref]$r, 16)
    [void][WinSz]::MoveWindow($h, $r.L, $r.T, $wPhys, 760, $true)
    Start-Sleep -Milliseconds 1500
    [void][WinSz]::DwmGetWindowAttribute($h, 9, [ref]$r, 16)
    $w = $r.R - $r.L; $hgt = $r.B - $r.T
    $bmp = New-Object System.Drawing.Bitmap($w, $hgt)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $hdc = $g.GetHdc()
    $ok = [WinSz]::PrintWindow($h, $hdc, 2)
    $g.ReleaseHdc($hdc)
    if (-not $ok) { throw "PrintWindow failed for $page@$w" }
    $bmp.Save($out, [System.Drawing.Imaging.ImageFormat]::Png)
    $g.Dispose(); $bmp.Dispose()
    Write-Host "captured $out ($w x $hgt)"
  } finally {
    if (-not $p.HasExited) { Stop-Process -Id $p.Id -Force }
  }
  Start-Sleep -Milliseconds 300
}

# Wide sweep: does anything break when the column stops growing?
ShootSize 'home'       2200 (Join-Path $outdir 'size-home-2200.png')
ShootSize 'typing'     2200 (Join-Path $outdir 'size-typing-2200.png')
ShootSize 'dictionary' 2200 (Join-Path $outdir 'size-dictionary-2200.png')
ShootSize 'playground' 2200 (Join-Path $outdir 'size-playground-2200.png')
ShootSize 'language'   2200 (Join-Path $outdir 'size-language-2200.png')
# Mid sizes: around the pane compact breakpoint and the 1000 cap.
ShootSize 'typing'     1300 (Join-Path $outdir 'size-typing-1300.png')
ShootSize 'dictionary' 1000 (Join-Path $outdir 'size-dictionary-1000.png')
ShootSize 'playground'  900 (Join-Path $outdir 'size-playground-900.png')
ShootSize 'typing'      760 (Join-Path $outdir 'size-typing-760.png')
Write-Host 'done'

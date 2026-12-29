# Screenshot the C# WinUI prototype, one PNG per page.
# Usage: powershell -NoProfile -ExecutionPolicy Bypass -File tools\shoot-config-winui.ps1
# Same technique as tools\shoot-config-gpui.ps1: PrintWindow with
# PW_RENDERFULLCONTENT — CopyFromScreen captures bare wallpaper from an
# automation shell (z-order/position race; see that script's notes).
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System;
using System.Runtime.InteropServices;
public class WinCs {
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr ctx);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("shcore.dll")] public static extern int SetProcessDpiAwareness(int awareness);
  [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr h, int attr, out RECT r, int cb);
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr hdc, uint flags);
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
}
"@

if (-not [WinCs]::SetProcessDpiAwarenessContext([IntPtr](-4))) {
  try { [WinCs]::SetProcessDpiAwareness(2) | Out-Null } catch { }
  [WinCs]::SetProcessDPIAware() | Out-Null
}

$root = Split-Path -Parent $PSScriptRoot        # crates/config-winui
$repo = Split-Path -Parent (Split-Path -Parent $root)
$exe = Join-Path $repo 'crates\config-winui\bin\Debug\net10.0-windows10.0.19041.0\win-x64\AvroKeyboardConfig.exe'
$outdir = Join-Path $repo 'docs\archive\mockups-design\cs-proto'
New-Item -ItemType Directory -Force -Path $outdir | Out-Null

function Shoot($page, $out) {
  $p = Start-Process -FilePath $exe -ArgumentList "--page=$page" -PassThru
  try {
    $h = [IntPtr]::Zero
    foreach ($wait in @(1500, 1500, 1500)) {
      Start-Sleep -Milliseconds $wait
      $p.Refresh()
      if ($p.HasExited) { throw "app exited during $page capture" }
      if ($p.MainWindowHandle -ne [IntPtr]::Zero) { $h = $p.MainWindowHandle; break }
    }
    if ($h -eq [IntPtr]::Zero) { throw "no window handle for $page" }
    [WinCs]::SetForegroundWindow($h) | Out-Null
    Start-Sleep -Milliseconds 2500
    $r = New-Object WinCs+RECT
    [WinCs]::DwmGetWindowAttribute($h, 9, [ref]$r, 16) | Out-Null  # DWMWA_EXTENDED_FRAME_BOUNDS
    $w = $r.R - $r.L; $hgt = $r.B - $r.T
    if ($w -le 0 -or $hgt -le 0) { throw "bad frame bounds for ${page}: $w x $hgt" }
    $bmp = New-Object System.Drawing.Bitmap($w, $hgt)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $hdc = $g.GetHdc()
    $ok = [WinCs]::PrintWindow($h, $hdc, 2)   # PW_RENDERFULLCONTENT
    $g.ReleaseHdc($hdc)
    if (-not $ok) { throw "PrintWindow failed for $page" }
    $bmp.Save($out, [System.Drawing.Imaging.ImageFormat]::Png)
    $g.Dispose(); $bmp.Dispose()
    Write-Host "captured $out ($w x $hgt)"
  } finally {
    if (-not $p.HasExited) { Stop-Process -Id $p.Id -Force }
  }
  Start-Sleep -Milliseconds 400
}

Shoot 'home'       (Join-Path $outdir 'home.png')
Shoot 'troubleshoot'     (Join-Path $outdir 'doctor.png')
Shoot 'typing'     (Join-Path $outdir 'typing.png')
Shoot 'dictionary' (Join-Path $outdir 'dictionary.png')
Shoot 'language'   (Join-Path $outdir 'language.png')
Shoot 'playground' (Join-Path $outdir 'playground.png')
Write-Host 'all shots done'

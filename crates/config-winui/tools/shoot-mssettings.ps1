# Reference capture: the REAL Windows 11 Settings app at wide and narrow
# widths, to mirror its responsive behavior. Same PrintWindow technique as
# shoot-config-winui.ps1 (PW_RENDERFULLCONTENT — CopyFromScreen gets wallpaper
# from an automation shell).
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System;
using System.Runtime.InteropServices;
public class WinRef {
  [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr ctx);
  [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr h, int attr, out RECT r, int cb);
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr hdc, uint flags);
  [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr h, int x, int y, int w, int hh, bool repaint);
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
}
"@
[void][WinRef]::SetProcessDpiAwarenessContext([IntPtr](-4))

# Repo root = three levels above this script (tools\ → config-winui\ →
# crates\ → repo) — never a hardcoded clone path (#36).
$repo = Split-Path -Parent (Split-Path -Parent (Split-Path -Parent $PSScriptRoot))
$outdir = Join-Path $repo 'docs\archive\mockups-design\cs-proto\ref'
New-Item -ItemType Directory -Force -Path $outdir | Out-Null

Start-Process "ms-settings:"
$proc = $null
foreach ($wait in @(1500, 1500, 1500, 1500)) {
  Start-Sleep -Milliseconds $wait
  # UWP window hosting: the visible frame belongs to ApplicationFrameHost.
  $proc = Get-Process ApplicationFrameHost -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowTitle -match 'Settings' } | Select-Object -First 1
  if ($proc) { break }
}
if (-not $proc) { throw "Settings window not found" }
$h = $proc.MainWindowHandle

function Shot($name) {
  $r = New-Object WinRef+RECT
  [void][WinRef]::DwmGetWindowAttribute($h, 9, [ref]$r, 16)
  $w = $r.R - $r.L; $hh = $r.B - $r.T
  $bmp = New-Object System.Drawing.Bitmap($w, $hh)
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $hdc = $g.GetHdc()
  $ok = [WinRef]::PrintWindow($h, $hdc, 2)
  $g.ReleaseHdc($hdc)
  if (-not $ok) { throw "PrintWindow failed" }
  $out = Join-Path $outdir "$name.png"
  $bmp.Save($out, [System.Drawing.Imaging.ImageFormat]::Png)
  $g.Dispose(); $bmp.Dispose()
  Write-Host "$name -> $out ($w x $hh)"
}

Shot "settings-wide"
# Narrow: 560 logical * scale
$r = New-Object WinRef+RECT
[void][WinRef]::DwmGetWindowAttribute($h, 9, [ref]$r, 16)
$scale = 1.5
[void][WinRef]::MoveWindow($h, $r.L, $r.T, [int](560 * $scale), $r.B - $r.T, $true)
Start-Sleep -Milliseconds 1200
Shot "settings-narrow"
taskkill /f /im SystemSettings.exe 2>$null | Out-Null
Write-Host "done"

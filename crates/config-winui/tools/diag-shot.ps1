# Diagnostic: full-screen capture + window rect of the C# prototype.
# Usage: powershell -NoProfile -ExecutionPolicy Bypass -File tools\diag-shot.ps1
$ErrorActionPreference = "Stop"

Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public class W3 {
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L; public int T; public int R; public int B; }
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h, out RECT r);
}
"@
[void][W3]::SetProcessDPIAware()

$p = Get-Process AvroKeyboardConfig -ErrorAction Stop
"pid=$($p.Id) hwnd=$($p.MainWindowHandle) title='$($p.MainWindowTitle)'"

$rect = New-Object W3+RECT
if ($p.MainWindowHandle -ne [IntPtr]::Zero) {
    [void][W3]::GetWindowRect($p.MainWindowHandle, [ref]$rect)
    "window rect: L=$($rect.L) T=$($rect.T) R=$($rect.R) B=$($rect.B)"
} else {
    "no MainWindowHandle"
}

$vs = [System.Windows.Forms.SystemInformation]::VirtualScreen
"virtual screen: L=$($vs.X) T=$($vs.Y) W=$($vs.Width) H=$($vs.Height)"

$bmp = New-Object System.Drawing.Bitmap($vs.Width, $vs.Height)
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.CopyFromScreen($vs.X, $vs.T, 0, 0, $bmp.Size)
$out = "C:\Users\Siyam\AppData\Local\Temp\cs-full.png"
$bmp.Save($out, [System.Drawing.Imaging.ImageFormat]::Png)
$g.Dispose(); $bmp.Dispose()
"saved: $out"

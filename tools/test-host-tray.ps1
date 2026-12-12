# Functional test for the always-on host (crates/host → AvroKeyboardHost.exe):
# tray icon + badge, left-click toggle, hotkey delivery, settings-save wake,
# single-instance spawn — observable channels only (avro_config.log markers,
# tray UIA names, WM_HOTKEY); the session input is toggled an even number of
# times (restored).
#
# Usage: powershell -NoProfile -ExecutionPolicy Bypass -File tools\test-host-tray.ps1
$ErrorActionPreference = 'Continue'
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
Add-Type @"
using System;
using System.Runtime.InteropServices;
public class HostT {
  public delegate bool EnumProc(IntPtr h, IntPtr lp);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr lp);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassNameW(IntPtr h, System.Text.StringBuilder sb, int max);
  [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h, uint msg, UIntPtr wp, IntPtr lp);
  public static IntPtr HwndByClass(string want) {
    IntPtr hit = IntPtr.Zero;
    EnumWindows(delegate(IntPtr h, IntPtr lp) {
      var sb = new System.Text.StringBuilder(256);
      GetClassNameW(h, sb, 256);
      if (sb.ToString() == want) { hit = h; return false; }
      return true;
    }, IntPtr.Zero);
    return hit;
  }
  public static System.Collections.Generic.List<IntPtr> WindowsByClassLike(string like) {
    var hits = new System.Collections.Generic.List<IntPtr>();
    EnumWindows(delegate(IntPtr h, IntPtr lp) {
      var sb = new System.Text.StringBuilder(256);
      GetClassNameW(h, sb, 256);
      if (sb.ToString().ToLower().Contains(like)) hits.Add(h);
      return true;
    }, IntPtr.Zero);
    return hits;
  }
}
"@

# Repo root = parent of this script's tools\ folder — never a hardcoded
# clone path (the old GPUI-clone constant silently tested the wrong tree).
$repo = Split-Path -Parent $PSScriptRoot
$hostExe = Join-Path $repo 'target\debug\AvroKeyboardHost.exe'
$csExe = Join-Path $repo 'crates\config-winui\bin\Debug\net10.0-windows10.0.19041.0\win-x64\AvroKeyboardConfig.exe'
$log = Join-Path $env:TEMP 'avro_config.log'
$script:fails = 0
function Assert($cond, $id, $why) {
  if ($cond) { Write-Host "PASS $id" } else { $script:fails++; Write-Host "FAIL $id :: $why" }
}
function LogLines {
  if (-not (Test-Path $log)) { return @() }
  [System.IO.File]::ReadAllLines($log, [System.Text.Encoding]::UTF8)
}
function CountMarker($text) { @(LogLines | Where-Object { $_ -like ("*$text*") }).Count }
function WaitMarker($text, $base, $seconds) {
  $deadline = (Get-Date).AddSeconds($seconds)
  while ((Get-Date) -lt $deadline) {
    if ((CountMarker $text) -gt $base) { return $true }
    Start-Sleep -Milliseconds 200
  }
  return $false
}
$ae = [System.Windows.Automation.AutomationElement]
$btnCond = New-Object System.Windows.Automation.PropertyCondition(
  [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
  [System.Windows.Automation.ControlType]::Button)

function Find-OurTrayIcon {
  # Win11: a fresh icon lands in the OVERFLOW flyout — a XAML island that only
  # exists in the UIA tree while the chevron flyout is open. So: search the
  # promoted taskbar buttons first, then open the chevron and search
  # overflow-classed top-level windows. Ours carries "Avro Keyboard — <mode>"
  # vs classic 5.6's "Avro Keyboard.Running…"; the overflow renders the name
  # with a leading space, so no ^ anchor and both dash styles are accepted.
  $pattern = '^\s*Avro Keyboard\s*[—-] '
  $candidates = @()
  $tray = $ae::FromHandle([HostT]::HwndByClass('Shell_TrayWnd'))
  if ($tray) { $candidates += @($tray.FindAll([System.Windows.Automation.TreeScope]::Descendants, $btnCond)) }
  foreach ($el in $candidates) {
    if ($el.Current.Name -match $pattern) { return $el }
  }
  # Not promoted: open the chevron flyout and search overflow-classed windows.
  if ($tray) {
    $chevron = $null
    foreach ($el in @($tray.FindAll([System.Windows.Automation.TreeScope]::Descendants, $btnCond))) {
      if ($el.Current.Name -eq 'Show Hidden Icons') { $chevron = $el; break }
    }
    if ($chevron) {
      try { ($chevron.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern)).Invoke() } catch { }
      Start-Sleep -Milliseconds 900
    }
  }
  foreach ($like in @('overflow', 'xamlisland', 'xamlexplorer')) {
    foreach ($h in [HostT]::WindowsByClassLike($like)) {
      $el = $ae::FromHandle($h)
      if (-not $el) { continue }
      foreach ($b in @($el.FindAll([System.Windows.Automation.TreeScope]::Descendants, $btnCond))) {
        if ($b.Current.Name -match $pattern) { return $b }
      }
    }
  }
  return $null
}

# ---- 0. fresh host ----------------------------------------------------------
# The host's log is OPT-IN since #66 (DebugLogging, default NO): the markers
# asserted below only appear when the flag is YES. Enable it for the run and
# restore the previous value at the end (cleanup section).
$regPath = 'HKCU:\Software\OmicronLab\AvroKeyboard'
$prevDebug = $null
if (Test-Path $regPath) { $prevDebug = (Get-ItemProperty $regPath -Name DebugLogging -ErrorAction SilentlyContinue).DebugLogging }
New-Item -Path $regPath -Force | Out-Null
Set-ItemProperty $regPath -Name DebugLogging -Value 'YES'
Get-Process AvroKeyboardHost -ErrorAction SilentlyContinue | Stop-Process -Force
Get-Process AvroKeyboardConfig -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Milliseconds 600
$base = CountMarker 'host: loop running (event-driven)'
$p = Start-Process -FilePath $hostExe -PassThru
Start-Sleep -Seconds 2

# ---- 1. boot markers --------------------------------------------------------
Assert (WaitMarker 'host: loop running (event-driven)' $base 5) 'T1 host boots into the event loop' 'no loop line in avro_config.log'
Assert ((CountMarker 'host hotkey: registered VK') -ge 1) 'T2 hotkey registered from persisted combo' 'no registration line'
$bootBadge = @(LogLines | Where-Object { $_ -like '*host badge:*' } | Select-Object -Last 1)
Assert ($bootBadge -like '*host badge: *') 'T3 boot badge synced from real foreground mode' "last badge line: '$bootBadge'"
Assert ((CountMarker 'running headless') -eq 0) 'T3b tray icon accepted (NIM_ADD ok)' 'log says running headless'

# ---- 2. tray icon presence + badge name ------------------------------------
$icon = Find-OurTrayIcon
Assert ($null -ne $icon) 'T4 our tray icon reachable (promoted or overflow)' 'no button named "Avro Keyboard — *" anywhere in tray/overflow'
if ($icon) {
  $name = $icon.Current.Name
  Write-Host "  tray icon name: '$name'"
  Assert ($name -match '— (বাংলা|English)') 'T5 tooltip carries the mode badge' "name='$name'"
}

# ---- 3. left-click toggle via UIA Invoke (x2, restores state) ---------------
$clickBase = CountMarker 'host: tray left-click toggling'
if ($icon) {
  try {
    $inv = $icon.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern)
    $inv.Invoke()
    $ok = WaitMarker 'host: tray left-click toggling' $clickBase 5
    Assert $ok 'T6 tray left-click reaches the host' "no click line (Invoke may be unsupported on this icon)"
    if ($ok) {
      Assert ((CountMarker 'host toggle:') -gt 0) 'T7 click ran a real input toggle' 'no toggle line'
      Start-Sleep -Milliseconds 900   # past the click debounce
      $inv.Invoke()
      $ok2 = WaitMarker 'host: tray left-click toggling' ($clickBase + 1) 5
      Assert $ok2 'T8 second click still toggles (debounce releases)' 'no second click line'
    }
  } catch {
    Assert $false 'T6 tray left-click reaches the host' $_.Exception.Message
  }
}

# ---- 4. hotkey delivery (the exact message the OS posts) --------------------
$hwnd = [HostT]::HwndByClass('AvroKeyboardHostWindow')
Assert ($hwnd -ne [IntPtr]::Zero) 'T9 hidden host window findable' 'EnumWindows found no AvroKeyboardHostWindow'
$togBase = CountMarker 'host toggle:'
if ($hwnd -ne [IntPtr]::Zero) {
  $wmHotkey = 0x0312; $id = 0x3001
  [void][HostT]::PostMessageW($hwnd, $wmHotkey, [UIntPtr]::new([uint64]$id), [IntPtr]::Zero)
  $ok = WaitMarker 'host: WM_HOTKEY (armed=True)' 0 5
  Assert $ok 'T10 WM_HOTKEY delivered + armed' 'no WM_HOTKEY line'
  Assert (WaitMarker 'host toggle:' $togBase 3) 'T11 hotkey toggled the input' 'no toggle line'
  Start-Sleep -Milliseconds 400   # release gate re-arms (key not physically held)
  Assert ((CountMarker 'host: re-armed') -ge 1) 'T12 release gate re-arms' 'no re-armed line'
  [void][HostT]::PostMessageW($hwnd, $wmHotkey, [UIntPtr]::new([uint64]$id), [IntPtr]::Zero)
  Start-Sleep -Milliseconds 800
  Assert ((CountMarker 'host toggle:') -ge ($togBase + 2)) 'T13 second press fires (state restored)' 'no second toggle'
}

# ---- 5. settings-save wake (the event a settings Save raises) ---------------
$regBase = CountMarker 'host hotkey: registered VK'
if (Test-Path $csExe) {
  Start-Process -FilePath $csExe -ArgumentList '--selftest' -Wait -WindowStyle Hidden
  $ok = WaitMarker 'host hotkey: registered VK' $regBase 8
  Assert $ok 'T14 host-signal event wakes the host (hotkey reloaded)' 'no re-registration after signal'
} else {
  Write-Host 'SKIP T14 (C# selftest exe not found)'
}

# ---- 6. single-instance: second launch signals + spawns settings ------------
# The host spawns the WinUI app (AvroKeyboardConfig.exe) — via its sibling,
# or the dev-tree walk from target\debug.
$second = Start-Process -FilePath $hostExe -PassThru
$spawned = $false
$deadline = (Get-Date).AddSeconds(12)
while ((Get-Date) -lt $deadline) {
  if (Get-Process AvroKeyboardConfig -ErrorAction SilentlyContinue) { $spawned = $true; break }
  Start-Sleep -Milliseconds 300
}
Assert ($second.HasExited) 'T15 second host instance exits' 'second instance still running'
Assert $spawned 'T16 second launch reveals the settings window (WinUI spawned)' 'no AvroKeyboardConfig process'
Assert ((CountMarker 'host settings launch:') -ge 1) 'T17 spawn logged' 'no settings-launch line'

# ---- cleanup: close spawned settings + stop the test host -------------------
Get-Process AvroKeyboardConfig -ErrorAction SilentlyContinue | Stop-Process -Force
if (-not $p.HasExited) { Stop-Process -Id $p.Id -Force }
# Restore the DebugLogging opt-in state (default: remove the key entirely).
if ($null -ne $prevDebug) {
  Set-ItemProperty $regPath -Name DebugLogging -Value $prevDebug
} else {
  Remove-ItemProperty $regPath -Name DebugLogging -ErrorAction SilentlyContinue
}

Write-Host "DONE failures=$script:fails"
exit $script:fails

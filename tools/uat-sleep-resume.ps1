# UAT runbook for issue #9 (T6d; symptom data in the Followup note preserved
# in git history): does the host's tray + mode-switch hotkey survive
# SLEEP/RESUME and RDP disconnect/reconnect?
#
# These transitions suspend/drop the interactive session and CANNOT be
# simulated by automation on the dev box (issue #9 comments 2026-10-03 and
# 2026-11-06). This script therefore drives the HUMAN through each
# transition and snapshots around it what automation CAN capture:
#   - host process alive, same PID, across the transition
#   - %TEMP%\avro_config.log hotkey-rebind line count (informational)
#   - host CPU delta across the transition (battery-CPU symptom: the host is
#     event-driven, armed-INFINITE MsgWaitForMultipleObjectsEx, so the delta
#     must stay near zero; a jump means a busy-spin regression)
#   - after the transition, REAL interactions must produce fresh log
#     markers: a mode-hotkey press -> 'host: WM_HOTKEY (armed=true)'
#     (main.rs:444), a tray left-click -> 'host: tray left-click toggling'
#     (main.rs:528). Both toggle real input; the prompts tell you when to
#     press/click again to restore.
#
# The suspend/RDP transition itself and the VISUAL tray/badge confirmation
# stay with the human. Paste the full console output into issue #9 as the
# manual-pass record.
#
# NOTE: this runbook adds NO session/power handlers to the host. The host
# intentionally has no WM_POWERBROADCAST handling (grep crates/ empty,
# 2026-11-06); WTS session-change re-publish of BadgeHwnd was added
# separately in #183, so the RDP reconnect leg now exercises live host
# handling. If a leg FAILS, the fix is a separate scope decision on the
# issue, not part of this runbook.
#
# Run the SLEEP/RESUME leg on the physical console (sleeping from inside an
# RDP session is not representative). Run the RDP leg wherever an RDP
# reconnect is actually reachable.
#
# Usage: powershell -NoProfile -ExecutionPolicy Bypass -File tools\uat-sleep-resume.ps1
$ErrorActionPreference = 'Continue'

# Repo root = parent of this script's tools\ folder - never a hardcoded
# clone path (same rule as tools\test-host-tray.ps1).
$repo = Split-Path -Parent $PSScriptRoot
$hostExe = Join-Path $repo 'target\debug\AvroKeyboardHost.exe'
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
function Wait-Human($text) {
  Write-Host ''
  Write-Host ">> $text" -ForegroundColor Cyan
  Read-Host 'press Enter when done' | Out-Null
}
function Snapshot {
  $p = Get-Process AvroKeyboardHost -ErrorAction SilentlyContinue | Select-Object -First 1
  [pscustomobject]@{
    ProcId     = if ($p) { $p.Id } else { 0 }
    CpuSeconds = if ($p) { $p.TotalProcessorTime.TotalSeconds } else { 0.0 }
    HotkeyReg  = CountMarker 'host hotkey: registered VK'
    Loop       = CountMarker 'host: loop running (event-driven)'
  }
}

Write-Host '=== issue #9 UAT: hotkey + tray across sleep/resume and RDP reconnect ==='

# ---- 0. preflight: a live host to observe -----------------------------------
# The host's log is OPT-IN since #66 (DebugLogging, default NO): the WM_HOTKEY
# and tray-click markers asserted in the legs only appear when the flag is
# YES. Enable it and RESTART the host (it reads the flag at startup), then
# restore the previous value at the end.
$regPath = 'HKCU:\Software\OmicronLab\AvroKeyboard'
$prevDebug = $null
if (Test-Path $regPath) { $prevDebug = (Get-ItemProperty $regPath -Name DebugLogging -ErrorAction SilentlyContinue).DebugLogging }
New-Item -Path $regPath -Force | Out-Null
Set-ItemProperty $regPath -Name DebugLogging -Value 'YES'
Get-Process AvroKeyboardHost -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Milliseconds 600
$p = $null
if (Test-Path $hostExe) {
  Write-Host "starting $hostExe (DebugLogging=YES for this run) ..."
  Start-Process -FilePath $hostExe | Out-Null
  Start-Sleep -Seconds 2
  $p = Get-Process AvroKeyboardHost -ErrorAction SilentlyContinue | Select-Object -First 1
}
$pre = $null
if ($p) {
  $pre = Snapshot
  Write-Host ('baseline: pid={0} cpu={1:N1}s hotkey-reg-lines={2} loop-lines={3}' -f `
    $pre.ProcId, $pre.CpuSeconds, $pre.HotkeyReg, $pre.Loop)
}
Assert ($null -ne $pre) 'P0 host running for the pass' 'no AvroKeyboardHost.exe; build + start it (tray) first'

function Run-Leg([string]$name, [string]$howto) {
  if (-not $script:pre) { return }
  $before = Snapshot
  Write-Host ''
  Write-Host ("=== LEG: $name ===") -ForegroundColor Cyan
  Wait-Human $howto

  $after = Get-Process AvroKeyboardHost -ErrorAction SilentlyContinue | Select-Object -First 1
  Assert ($null -ne $after) "$name A1 host process alive after transition" 'AvroKeyboardHost.exe is gone - it died across the transition'
  if ($after) {
    Assert ($after.Id -eq $before.ProcId) "$name A2 same PID (no crash/restart)" ("pid changed {0} -> {1}" -f $before.ProcId, $after.Id)
    $cpuDelta = $after.TotalProcessorTime.TotalSeconds - $before.CpuSeconds
    Write-Host ('  cpu delta across transition: {0:N1}s (armed-INFINITE event wait: expect near 0)' -f $cpuDelta)
    Assert ($cpuDelta -lt 10) "$name A3 cpu delta near zero (no busy-spin)" ("cpu grew {0:N1}s across the transition" -f $cpuDelta)
    Assert ((CountMarker 'host: loop running (event-driven)') -ge $before.Loop) "$name A4 loop marker still present" 'loop marker disappeared from avro_config.log'
  }
  $regAfter = CountMarker 'host hotkey: registered VK'
  Write-Host ('  hotkey-rebind lines: {0} -> {1} (host has NO resume handler by design; an increase means a settings reload happened around the transition)' -f $before.HotkeyReg, $regAfter)

  # Real hotkey press -> fresh WM_HOTKEY marker (lowercase 'true' as printed
  # by main.rs's format!("host: WM_HOTKEY (armed={})", h.armed)).
  $wmBase = CountMarker 'host: WM_HOTKEY (armed=true)'
  Wait-Human "NOW press your mode-switch hotkey (default Ctrl+F12) ONCE. If your input flips, press it again after ~2 s to restore (each press toggles real input)."
  Assert (WaitMarker 'host: WM_HOTKEY (armed=true)' $wmBase 8) "$name A5 hotkey delivery SURVIVED (fresh WM_HOTKEY marker)" 'no fresh WM_HOTKEY marker - the hotkey is dead after this transition'

  # Real tray click -> fresh click marker.
  $clickBase = CountMarker 'host: tray left-click toggling'
  Wait-Human 'NOW left-click the Avro tray icon ONCE (open the overflow chevron first if it is not promoted). If your input flipped, click again after ~2 s to restore.'
  Assert (WaitMarker 'host: tray left-click toggling' $clickBase 8) "$name A6 tray left-click SURVIVED (fresh click marker)" 'no fresh tray-click marker - the tray is dead after this transition'

  # Visual confirmation is human-only on purpose.
  $ans = Read-Host ("VISUAL: is the tray icon present with the expected tooltip ('Avro Keyboard' + Bangla/English mode) after $name? (y/n)")
  Assert ($ans -match '^[Yy]') "$name A7 visual tray/badge OK" 'human reports tray/badge wrong after the transition'
}

Run-Leg 'SLEEP/RESUME' 'Put the machine to sleep NOW (Start > Power > Sleep, or close the lid). Leave it asleep ~1 minute, wake it, sign back in.'
Run-Leg 'RDP DISCONNECT/RECONNECT' 'Disconnect the RDP session NOW (close the Remote Desktop window / disconnect the session). Wait ~1 minute, reconnect and sign back in.'

Write-Host ''
# Restore the DebugLogging opt-in state (default: remove the key entirely).
# The host keeps its startup-read flag until it next restarts.
if ($null -ne $prevDebug) {
  Set-ItemProperty $regPath -Name DebugLogging -Value $prevDebug
} else {
  Remove-ItemProperty $regPath -Name DebugLogging -ErrorAction SilentlyContinue
}
Write-Host ("DONE failures=$script:fails")
exit $script:fails

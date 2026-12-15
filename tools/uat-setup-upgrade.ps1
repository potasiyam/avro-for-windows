# #49 UAT: Burn setup-bundle UPGRADE (pre-release -> stable, or pre-release ->
# pre-release) on a Windows Sandbox or a clean VM. ASCII-only; PS 5.1.
#
# Why: releases/latest never returns a prerelease, so the first update an
# alpha install is offered is the stable bundle. launch_installer treats exit
# 0/3010/1641 as success and the host exits, so a Burn no-op would re-offer
# the same update forever (#49). This UAT proves the newer bundle REPLACES the
# installed one (ARP transition) and that the payload moved with it.
#
# Usage (elevated; this script itself runs INSIDE the sandbox/VM):
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools\uat-setup-upgrade.ps1
#     -InstalledBundle C:\in\AvroKeyboardSetup-0.0.1-alpha.7.exe -InstalledVersion 0.0.1-alpha.7
#     -UpgradeBundle   C:\in\AvroKeyboardSetup-0.0.1.exe         -UpgradeVersion   0.0.1
#     [-LogDir <dir>] [-ExpectPayloadChange] [-KeepInstalled] [-SelfTest]
#
# Windows Sandbox pattern (crates\installer\AGENTS.md): map the bundles
# read-only and a writable output folder in the .wsb, then run this script
# from a highest-privilege scheduled task in <LogonCommand>. The script never
# shuts the sandbox down; copy out <LogDir>\result.txt + summary.txt + the
# Burn logs (the per-package MSI log carries the reason).
#
# -ExpectPayloadChange: the two bundles must chain DIFFERENT MSI payloads (the
# MSI ProductCode or an installed file hash changes). Two bundles built from
# the SAME MSI prove the Burn transition only and must not pass this switch.
#
# -SelfTest: pure fixture run (no elevation, no install) of the ARP-state and
# version-order asserts; exit 0 only when every fixture expectation holds.
#
# Exit codes: 0 PASS, 1 install/assertion failure, 2 usage or elevation error.
param(
  [string]$InstalledBundle = '',
  [string]$InstalledVersion = '',
  [string]$UpgradeBundle = '',
  [string]$UpgradeVersion = '',
  [string]$LogDir = '',
  [switch]$ExpectPayloadChange,
  [switch]$KeepInstalled,
  [switch]$SelfTest
)
$ErrorActionPreference = 'Stop'

$script:LogDir = if ($LogDir) { $LogDir } else { Join-Path $env:TEMP 'avro-uat-upgrade' }
$script:Started = (Get-Date).ToString('yyyy-MM-dd HH:mm:ss')
$script:StepLines = New-Object System.Collections.Generic.List[string]

function Add-Step {
  param([string]$Text)
  $script:StepLines.Add($Text) | Out-Null
  Write-Host $Text
}

function Fail {
  param([string]$Message)
  Add-Step ('FAIL: ' + $Message)
}

function Stop-Usage {
  param([string]$Message)
  Write-Host ('usage error: ' + $Message)
  try {
    New-Item -ItemType Directory -Force -Path $script:LogDir | Out-Null
    Set-Content -LiteralPath (Join-Path $script:LogDir 'result.txt') -Value ('FAIL: ' + $Message) -Encoding Ascii
    Set-Content -LiteralPath (Join-Path $script:LogDir 'summary.txt') -Encoding Ascii -Value @(
      'Avro Keyboard setup upgrade UAT (#49)',
      ('started: ' + $script:Started),
      ('usage error: ' + $Message)
    )
  } catch {
  }
  exit 2
}

# ---- pure helpers (also exercised by -SelfTest) ----

# X.Y.Z[.W][-label.N|label-N]; the label order follows SemVer (alpha < beta
# < rc < stable), which is the order Burn's own version parser compares. Both
# separators are accepted because tag-derived build defines have used hyphens.
function ConvertTo-TaggedVersion {
  param([string]$Text)
  if ($Text -notmatch '^(\d+)\.(\d+)\.(\d+)(?:\.(\d+))?(?:-(alpha|beta|rc)[.-](\d+))?$') {
    throw ('cannot parse version ''' + $Text + ''' (expected X.Y.Z[-label.N])')
  }
  $fourth = if ($Matches[4]) { [int]$Matches[4] } else { 0 }
  $rank = 4
  $num = 0
  if ($Matches[5]) {
    $rank = @{ alpha = 1; beta = 2; rc = 3 }[$Matches[5]]
    $num = [int]$Matches[6]
  }
  return [pscustomobject]@{
    Core = @([int]$Matches[1], [int]$Matches[2], [int]$Matches[3], $fourth)
    Rank = $rank
    Num = $num
  }
}

# Returns -1, 0 or 1 (A below/equal/above B).
function Compare-TaggedVersion {
  param([string]$A, [string]$B)
  $va = ConvertTo-TaggedVersion $A
  $vb = ConvertTo-TaggedVersion $B
  for ($i = 0; $i -lt 4; $i++) {
    if ($va.Core[$i] -gt $vb.Core[$i]) { return 1 }
    if ($va.Core[$i] -lt $vb.Core[$i]) { return -1 }
  }
  if ($va.Rank -gt $vb.Rank) { return 1 }
  if ($va.Rank -lt $vb.Rank) { return -1 }
  if ($va.Num -gt $vb.Num) { return 1 }
  if ($va.Num -lt $vb.Num) { return -1 }
  return 0
}

# An MSI product writes WindowsInstaller=1; a Burn bundle writes
# BundleCachePath and never WindowsInstaller (burn engine registration.cpp).
function Get-ArpKind {
  param($Entry)
  $wi = 0
  if ($null -ne $Entry.PSObject.Properties['WindowsInstaller']) { $wi = [int]$Entry.WindowsInstaller }
  if ($wi -eq 1) { return 'msi' }
  if ($null -ne $Entry.PSObject.Properties['BundleCachePath'] -and $Entry.BundleCachePath) { return 'bundle' }
  return 'unknown'
}

function Format-ArpEntry {
  param($Entry)
  return ($Entry.DisplayName + ' [' + (Get-ArpKind $Entry) + '] version ' + $Entry.DisplayVersion + ' id ' + $Entry.PSChildName)
}

# Problems with one ARP snapshot. ExpectTotal -1 skips the count check but
# still demands exactly one bundle + one MSI (unless ExpectTotal is 0).
function Get-ArpProblems {
  param(
    [object[]]$Entries,
    [int]$ExpectTotal = -1,
    [string]$ExpectBundleVersion = '',
    [string]$ForbidVersion = ''
  )
  $entries = @($Entries)
  $problems = New-Object System.Collections.Generic.List[string]
  $bundles = @($entries | Where-Object { (Get-ArpKind $_) -eq 'bundle' })
  $msis = @($entries | Where-Object { (Get-ArpKind $_) -eq 'msi' })
  $unknown = @($entries | Where-Object { (Get-ArpKind $_) -eq 'unknown' })
  if ($unknown.Count -gt 0) {
    $problems.Add('unclassifiable ARP entr(ies): ' + (($unknown | ForEach-Object { Format-ArpEntry $_ }) -join '; ')) | Out-Null
  }
  if ($ExpectTotal -ge 0 -and $entries.Count -ne $ExpectTotal) {
    $problems.Add('expected ' + $ExpectTotal + ' ''Avro Keyboard for Windows'' ARP entr(ies), found ' + $entries.Count) | Out-Null
  }
  if ($ExpectTotal -ne 0) {
    if ($bundles.Count -ne 1) { $problems.Add('expected exactly one bundle ARP entry, found ' + $bundles.Count) | Out-Null }
    if ($msis.Count -ne 1) { $problems.Add('expected exactly one MSI ARP entry, found ' + $msis.Count) | Out-Null }
  }
  if ($ExpectBundleVersion -and $bundles.Count -eq 1 -and $bundles[0].DisplayVersion -ne $ExpectBundleVersion) {
    $problems.Add('bundle DisplayVersion is ''' + $bundles[0].DisplayVersion + ''', expected ''' + $ExpectBundleVersion + '''') | Out-Null
  }
  if ($ForbidVersion) {
    $still = @($entries | Where-Object { $_.DisplayVersion -eq $ForbidVersion })
    if ($still.Count -gt 0) {
      $problems.Add('version ''' + $ForbidVersion + ''' is STILL installed - the upgrade did not replace it') | Out-Null
    }
  }
  return $problems.ToArray()
}

# ---- self-test ----

function Assert-SelfTest {
  param([string]$Name, [bool]$Condition, [string]$Detail = '')
  if ($Condition) {
    Write-Host ('PASS ' + $Name)
    return $true
  }
  $suffix = if ($Detail) { ': ' + $Detail } else { '' }
  Write-Host ('FAIL ' + $Name + $suffix)
  return $false
}

function Assert-Fixture {
  param([string]$Name, [string[]]$Problems, [bool]$ExpectProblems)
  $want = if ($ExpectProblems) { 'problems' } else { 'no problems' }
  $got = if ($Problems.Count -eq 0) { 'no problems' } else { ($Problems -join '; ') }
  return Assert-SelfTest ($Name + ' (expect ' + $want + ')') (($Problems.Count -gt 0) -eq $ExpectProblems) $got
}

function New-TestEntry {
  param([string]$Version, [switch]$Msi)
  $entry = [pscustomobject]@{
    DisplayName = 'Avro Keyboard for Windows'
    DisplayVersion = $Version
    PSChildName = '{11111111-1111-1111-1111-111111111111}'
  }
  if ($Msi) {
    $entry | Add-Member -NotePropertyName WindowsInstaller -NotePropertyValue 1
  } else {
    $entry | Add-Member -NotePropertyName BundleCachePath -NotePropertyValue 'C:\ProgramData\Package Cache\test\setup.exe'
  }
  return $entry
}

function New-UnknownEntry {
  return [pscustomobject]@{
    DisplayName = 'Avro Keyboard for Windows'
    DisplayVersion = '9.9.9'
    PSChildName = '{22222222-2222-2222-2222-222222222222}'
  }
}

function Invoke-SelfTest {
  Write-Host 'uat-setup-upgrade self-test (fixtures only; no elevation, no install)'
  $ok = $true

  $clean = @((New-TestEntry '0.0.1'), (New-TestEntry '0.0.1' -Msi))
  $ok = (Assert-Fixture 'clean prerelease -> stable' @(Get-ArpProblems -Entries $clean -ExpectTotal 2 -ExpectBundleVersion '0.0.1' -ForbidVersion '0.0.1-alpha.7') $false) -and $ok

  $pre = @((New-TestEntry '0.0.1-alpha.8'), (New-TestEntry '0.0.1' -Msi))
  $ok = (Assert-Fixture 'clean prerelease -> prerelease' @(Get-ArpProblems -Entries $pre -ExpectTotal 2 -ExpectBundleVersion '0.0.1-alpha.8' -ForbidVersion '0.0.1-alpha.7') $false) -and $ok

  # The MSI ARP DisplayVersion is the base X.Y.Z (its ProductVersion drops the
  # label); only the bundle entry carries the full prerelease version.
  $noop = @((New-TestEntry '0.0.1-alpha.7'), (New-TestEntry '0.0.1' -Msi))
  $ok = (Assert-Fixture 'Burn no-op (old version still installed)' @(Get-ArpProblems -Entries $noop -ExpectTotal 2 -ExpectBundleVersion '0.0.1' -ForbidVersion '0.0.1-alpha.7') $true) -and $ok

  $orphan = @((New-TestEntry '0.0.1'))
  $ok = (Assert-Fixture 'orphan bundle without its MSI' @(Get-ArpProblems -Entries $orphan -ExpectTotal 2 -ExpectBundleVersion '0.0.1') $true) -and $ok

  $double = @((New-TestEntry '0.0.1'), (New-TestEntry '0.0.1-alpha.7'), (New-TestEntry '0.0.1' -Msi))
  $ok = (Assert-Fixture 'two bundles after a failed replace' @(Get-ArpProblems -Entries $double -ExpectTotal 2 -ExpectBundleVersion '0.0.1') $true) -and $ok

  $leftover = @((New-TestEntry '0.0.1'), (New-TestEntry '0.0.1' -Msi), (New-TestEntry '0.0.1' -Msi))
  $ok = (Assert-Fixture 'leftover duplicate MSI next to the new bundle' @(Get-ArpProblems -Entries $leftover -ExpectTotal 2 -ExpectBundleVersion '0.0.1') $true) -and $ok

  $unknown = @(New-UnknownEntry)
  $ok = (Assert-Fixture 'unclassifiable ARP entry' @(Get-ArpProblems -Entries $unknown -ExpectTotal 1) $true) -and $ok

  $ok = (Assert-SelfTest 'stable is newer than its prerelease' ((Compare-TaggedVersion '0.0.1' '0.0.1-alpha.7') -eq 1)) -and $ok
  $ok = (Assert-SelfTest 'alpha.8 is newer than alpha.7' ((Compare-TaggedVersion '0.0.1-alpha.8' '0.0.1-alpha.7') -eq 1)) -and $ok
  $ok = (Assert-SelfTest 'beta.1 is newer than alpha.9' ((Compare-TaggedVersion '0.0.1-beta.1' '0.0.1-alpha.9') -eq 1)) -and $ok
  $ok = (Assert-SelfTest 'downgrade direction is detected' ((Compare-TaggedVersion '0.0.1-alpha.7' '0.0.1') -eq -1)) -and $ok
  $ok = (Assert-SelfTest 'equal versions compare equal' ((Compare-TaggedVersion '0.0.1-alpha.7' '0.0.1-alpha.7') -eq 0)) -and $ok
  $ok = (Assert-SelfTest 'hyphen prerelease separator is accepted' ((Compare-TaggedVersion '0.0.1-alpha-7' '0.0.1-alpha.7') -eq 0)) -and $ok

  if (-not $ok) {
    Write-Host 'self-test FAILED'
    return 1
  }
  Write-Host 'self-test PASS'
  return 0
}

# ---- live-flow helpers ----

function Get-AvroArpEntries {
  # Burn registers under HKLM when the bundle is per-machine and under HKCU
  # otherwise (registration.cpp chooses the hive); the MSI is per-machine, so
  # all three views are read. Classic Avro Keyboard 5.6 is named 'Avro
  # Keyboard 5.6.0' and never matches this prefix.
  $roots = @(
    'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\*',
    'HKLM:\SOFTWARE\Wow6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*',
    'HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\*'
  )
  $found = New-Object System.Collections.Generic.List[object]
  foreach ($root in $roots) {
    foreach ($item in @(Get-ItemProperty -Path $root -ErrorAction SilentlyContinue)) {
      if ($item -and $item.PSObject.Properties['DisplayName'] -and $item.DisplayName -like 'Avro Keyboard for Windows*') {
        $found.Add($item) | Out-Null
      }
    }
  }
  return $found.ToArray()
}

function Assert-ArpState {
  param(
    [string]$Label,
    [object[]]$Entries,
    [int]$ExpectTotal = -1,
    [string]$ExpectBundleVersion = '',
    [string]$ForbidVersion = ''
  )
  $shown = if (@($Entries).Count -gt 0) { (@($Entries) | ForEach-Object { Format-ArpEntry $_ }) -join '; ' } else { 'none' }
  Add-Step ('ARP ' + $Label + ': ' + $shown)
  $problems = @(Get-ArpProblems -Entries $Entries -ExpectTotal $ExpectTotal -ExpectBundleVersion $ExpectBundleVersion -ForbidVersion $ForbidVersion)
  if ($problems.Count -gt 0) {
    throw ('ARP ' + $Label + ': ' + ($problems -join '; '))
  }
}

function Get-MsiProductCode {
  param([object[]]$Entries)
  $msis = @(@($Entries) | Where-Object { (Get-ArpKind $_) -eq 'msi' })
  if ($msis.Count -ne 1) { throw ('expected exactly one MSI ARP entry, found ' + $msis.Count) }
  return $msis[0].PSChildName
}

function Get-PayloadSnapshot {
  $root = Join-Path $env:ProgramFiles 'Avro Keyboard'
  $dll = Join-Path $root 'AvroKeyboard.dll'
  $hostExe = Join-Path $root 'AvroKeyboardHost.exe'
  $cfg = Join-Path $root 'config\AvroKeyboardConfig.exe'
  foreach ($file in @($dll, $hostExe, $cfg)) {
    if (-not (Test-Path -LiteralPath $file)) { throw ('installed payload file missing: ' + $file) }
  }
  # The host carries AVRO_FULL_VERSION, which drives the update loop condition.
  return [pscustomobject]@{
    Dll = (Get-FileHash -LiteralPath $dll -Algorithm SHA256).Hash.ToLower()
    Host = (Get-FileHash -LiteralPath $hostExe -Algorithm SHA256).Hash.ToLower()
    Config = (Get-FileHash -LiteralPath $cfg -Algorithm SHA256).Hash.ToLower()
  }
}

function Stop-AvroProcesses {
  # F15 trap: a running config exe (or the host) locks its image and a silent
  # update leaves the OLD executable in place while still exiting 0.
  foreach ($name in @('AvroKeyboardHost', 'AvroKeyboardConfig')) {
    $procs = @(Get-Process -Name $name -ErrorAction SilentlyContinue)
    if ($procs.Count -gt 0) {
      $procs | Stop-Process -Force
      Add-Step ('stopped ' + $name + ' (' + $procs.Count + ' process(es))')
    }
  }
  Start-Sleep -Milliseconds 500
  foreach ($name in @('AvroKeyboardHost', 'AvroKeyboardConfig')) {
    if (@(Get-Process -Name $name -ErrorAction SilentlyContinue).Count -gt 0) {
      throw ($name + ' is still running after a forced stop')
    }
  }
  Add-Step 'host/config processes: none running'
}

function Invoke-SetupBundle {
  param([string]$Bundle, [string]$LogPath, [string[]]$ExtraArguments)
  if (Test-Path -LiteralPath $LogPath) { Remove-Item -LiteralPath $LogPath -Force }
  $argumentList = @()
  if ($ExtraArguments) { $argumentList += $ExtraArguments }
  $argumentList += @('/quiet', '/log', ('"' + $LogPath + '"'))
  $proc = Start-Process -FilePath $Bundle -ArgumentList $argumentList -Wait -PassThru
  return [pscustomobject]@{ ExitCode = $proc.ExitCode; LogPath = $LogPath }
}

function Complete-Run {
  param([string]$Outcome)
  $resultPath = Join-Path $script:LogDir 'result.txt'
  $summaryPath = Join-Path $script:LogDir 'summary.txt'
  $header = @(
    'Avro Keyboard setup upgrade UAT (#49)',
    ('started: ' + $script:Started),
    ('installed bundle: ' + $script:InstalledBundle + ' (' + $script:InstalledVersion + ')'),
    ('upgrade bundle: ' + $script:UpgradeBundle + ' (' + $script:UpgradeVersion + ')'),
    ('expect payload change: ' + $script:ExpectPayloadChange),
    ('log dir: ' + $script:LogDir),
    ''
  )
  Set-Content -LiteralPath $summaryPath -Value $header -Encoding Ascii
  Add-Content -LiteralPath $summaryPath -Value $script:StepLines -Encoding Ascii
  Add-Content -LiteralPath $summaryPath -Value @('', ('result: ' + $Outcome)) -Encoding Ascii
  Set-Content -LiteralPath $resultPath -Value $Outcome -Encoding Ascii
  Write-Host ('RESULT: ' + $Outcome)
}

# ---- main ----

if ($SelfTest) {
  exit (Invoke-SelfTest)
}

if (-not $InstalledBundle -or -not $InstalledVersion -or -not $UpgradeBundle -or -not $UpgradeVersion) {
  Stop-Usage '-InstalledBundle, -InstalledVersion, -UpgradeBundle and -UpgradeVersion are required (or pass -SelfTest)'
}
if ($InstalledVersion -eq $UpgradeVersion) {
  Stop-Usage 'InstalledVersion and UpgradeVersion are the same - pass the two different builds'
}
foreach ($version in @($InstalledVersion, $UpgradeVersion)) {
  try {
    $null = ConvertTo-TaggedVersion $version
  } catch {
    Stop-Usage $_.Exception.Message
  }
}
if ((Compare-TaggedVersion $UpgradeVersion $InstalledVersion) -le 0) {
  Stop-Usage ('UpgradeVersion ''' + $UpgradeVersion + ''' is not newer than InstalledVersion ''' + $InstalledVersion + ''' - Burn refuses a downgrade and this UAT tests the upgrade direction (check for swapped arguments)')
}
foreach ($pair in @(@($InstalledBundle, $InstalledVersion), @($UpgradeBundle, $UpgradeVersion))) {
  $path = $pair[0]
  $version = $pair[1]
  if (-not (Test-Path -LiteralPath $path)) { Stop-Usage ('setup bundle not found: ' + $path) }
  $want = 'AvroKeyboardSetup-' + $version + '.exe'
  if ((Split-Path -Leaf $path) -ne $want) {
    Stop-Usage ('bundle ''' + $path + ''' is not named ''' + $want + ''' - a renamed bundle would break the swapped-argument check')
  }
}

$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
$principal = New-Object Security.Principal.WindowsPrincipal($identity)
if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
  Write-Host 'elevation required: the bundle installs the per-machine MSI and registers the TIP under HKLM.'
  Write-Host 'Windows Sandbox: run this script from a highest-privilege scheduled task in the .wsb <LogonCommand> (crates\installer\AGENTS.md).'
  Stop-Usage 'not running elevated (Administrator)'
}

try {
  New-Item -ItemType Directory -Force -Path $script:LogDir | Out-Null
} catch {
  Write-Host ('cannot create -LogDir ''' + $script:LogDir + '''')
  exit 2
}
$log1 = Join-Path $script:LogDir 'burn-install-1.log'
$log2 = Join-Path $script:LogDir 'burn-install-2.log'
$log3 = Join-Path $script:LogDir 'burn-uninstall.log'

try {
  Add-Step ('started ' + $script:Started + ' as ' + $env:USERNAME)
  Add-Step ('LogDir ' + $script:LogDir)

  $pre = @(Get-AvroArpEntries)
  if ($pre.Count -gt 0) {
    $shown = ($pre | ForEach-Object { Format-ArpEntry $_ }) -join '; '
    throw ('pre-install ARP is not clean: ' + $shown + ' - uninstall Avro Keyboard for Windows first; this UAT starts from a clean machine and cleans up after itself')
  }
  Add-Step 'pre-install ARP: none (classic Avro Keyboard 5.6 is named differently and is ignored)'

  Stop-AvroProcesses

  $r1 = Invoke-SetupBundle $InstalledBundle $log1 @()
  Add-Step ('install ' + $InstalledVersion + ' exit=' + $r1.ExitCode + ' log=' + $log1)
  if (@(0, 3010, 1641) -notcontains $r1.ExitCode) {
    throw ('installing ' + $InstalledVersion + ' failed with exit ' + $r1.ExitCode + ' (see ' + $log1 + ')')
  }
  if (-not (Test-Path -LiteralPath $log1) -or (Get-Item -LiteralPath $log1).Length -le 0) {
    throw ('Burn log missing or empty: ' + $log1)
  }

  $installed = @(Get-AvroArpEntries)
  Assert-ArpState ('installed ' + $InstalledVersion) $installed -ExpectTotal 2 -ExpectBundleVersion $InstalledVersion
  $code1 = Get-MsiProductCode $installed
  $hash1 = Get-PayloadSnapshot
  Add-Step ('installed MSI ProductCode ' + $code1)
  Add-Step ('installed payload dll ' + $hash1.Dll + ' host ' + $hash1.Host + ' config ' + $hash1.Config)

  $r2 = Invoke-SetupBundle $UpgradeBundle $log2 @()
  Add-Step ('upgrade ' + $UpgradeVersion + ' over ' + $InstalledVersion + ' exit=' + $r2.ExitCode + ' log=' + $log2)
  if (@(0, 3010, 1641) -notcontains $r2.ExitCode) {
    throw ('upgrade to ' + $UpgradeVersion + ' failed with exit ' + $r2.ExitCode + ' (see ' + $log2 + ')')
  }
  if (-not (Test-Path -LiteralPath $log2) -or (Get-Item -LiteralPath $log2).Length -le 0) {
    throw ('Burn log missing or empty: ' + $log2)
  }

  # The no-op loop detector: exit 0 above is not enough - the old version must
  # be GONE and the bundle DisplayVersion must be the upgrade version.
  $after = @(Get-AvroArpEntries)
  Assert-ArpState ('upgraded ' + $UpgradeVersion) $after -ExpectTotal 2 -ExpectBundleVersion $UpgradeVersion -ForbidVersion $InstalledVersion
  $code2 = Get-MsiProductCode $after
  $hash2 = Get-PayloadSnapshot
  Add-Step ('upgraded MSI ProductCode ' + $code2)
  Add-Step ('upgraded payload dll ' + $hash2.Dll + ' host ' + $hash2.Host + ' config ' + $hash2.Config)

  $changed = @()
  if ($code1 -ne $code2) { $changed += 'MSI ProductCode' }
  if ($hash1.Dll -ne $hash2.Dll) { $changed += 'AvroKeyboard.dll' }
  if ($hash1.Host -ne $hash2.Host) { $changed += 'AvroKeyboardHost.exe' }
  if ($hash1.Config -ne $hash2.Config) { $changed += 'AvroKeyboardConfig.exe' }
  $delta = if ($changed.Count -gt 0) { $changed -join ', ' } else { 'NONE' }
  Add-Step ('payload delta: ' + $delta)
  if ($ExpectPayloadChange -and $changed.Count -eq 0) {
    throw 'ExpectPayloadChange was passed but neither the MSI ProductCode nor the installed file hashes changed - these bundles chain the same MSI (a Burn-transition-only artifact); rebuild the upgrade from a different MSI'
  }

  if ($KeepInstalled) {
    Add-Step ('cleanup skipped (-KeepInstalled): Avro Keyboard for Windows ' + $UpgradeVersion + ' stays installed')
  } else {
    $r3 = Invoke-SetupBundle $UpgradeBundle $log3 @('/uninstall')
    Add-Step ('uninstall ' + $UpgradeVersion + ' exit=' + $r3.ExitCode + ' log=' + $log3)
    if (@(0, 3010, 1641) -notcontains $r3.ExitCode) {
      throw ('uninstalling ' + $UpgradeVersion + ' failed with exit ' + $r3.ExitCode + ' (see ' + $log3 + ')')
    }
    $final = @(Get-AvroArpEntries)
    Assert-ArpState 'after uninstall' $final -ExpectTotal 0
  }

  Complete-Run 'PASS'
  exit 0
} catch {
  $message = $_.Exception.Message
  Fail $message
  Add-Step 'the machine may still carry an Avro Keyboard for Windows install - uninstall it before re-running'
  Complete-Run ('FAIL: ' + $message)
  exit 1
}

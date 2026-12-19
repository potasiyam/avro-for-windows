# FINAL-GATE uninstall round-trip for the maintainer machine (ASCII-only; PS 5.1).
# Mirrors .github/workflows/release.yml silent round-trip asserts, extended with:
#   #97  font REGISTRATION entries (not just files)
#   #130 en-US fallback profile + Bangla description verified via codepoints
#   #132 config app presence-only
$ErrorActionPreference = 'Stop'
Start-Transcript -Path (Join-Path $env:TEMP 'uat-roundtrip.log') -Force
Write-Host "elevated script entered at $(Get-Date -Format 'HH:mm:ss')"
Set-Location (Split-Path -Parent $PSScriptRoot)

$avro = Get-Process | Where-Object { $_.ProcessName -eq 'Avro_Keyboard' }
if ($avro) {
  $avro | Stop-Process -Force
  Start-Sleep -Seconds 2
  if (Get-Process | Where-Object { $_.ProcessName -eq 'Avro_Keyboard' }) { throw 'classic Avro still running after kill' }
  Write-Host 'classic Avro 5.6: killed'
} else {
  Write-Host 'classic Avro 5.6: already off'
}

$ws = Get-Content (Join-Path (Get-Location) 'Cargo.toml') -Raw
$ver = ([regex]::Match($ws, '(?ms)\[workspace\.package\][^\[]*?version\s*=\s*"([^"]+)"')).Groups[1].Value
if (-not $ver) { throw 'cannot read [workspace.package].version from Cargo.toml' }
# A tag build stamps the Rust PEs with the X.Y.Z BASE (release.yml rewrites
# Cargo.toml before cargo build) while the config app keeps the FULL tag
# version (published with AvroVersion=asset_version) - assert each PE against
# what it actually carries: tag builds stamp the host with the base, local
# builds stamp it with the full workspace version, so accept exactly those two
# and nothing else (a prefix match would also accept 0.0.10 for base 0.0.1).
$baseVer = $ver -replace '-.*$', ''
$msi = "target\release\AvroKeyboard-$ver.msi"
if (-not (Test-Path $msi)) { Write-Error "MSI missing: $msi"; exit 1 }

$av = (Get-Item 'target\release\AvroKeyboardHost.exe').VersionInfo.FileVersion
if ($av -ne $baseVer -and $av -ne $ver) { throw "host FileVersion is $av - expected $baseVer (tag build) or $ver (local build)" }
Write-Host "PE VERSIONINFO: host $av (base $baseVer, workspace $ver)"

$tips = @(
  'HKLM:\SOFTWARE\Microsoft\CTF\TIP\{48E0917F-240B-4786-B6DF-9C20736E73E8}\LanguageProfile\0x00000445\{9A808248-44DC-43D6-B384-0005C5626714}',
  'HKLM:\SOFTWARE\Microsoft\CTF\TIP\{48E0917F-240B-4786-B6DF-9C20736E73E8}\LanguageProfile\0x00000845\{9A808248-44DC-43D6-B384-0005C5626714}'
)

$p = Start-Process msiexec -Wait -PassThru -ArgumentList '/i', $msi, '/qn', '/norestart'
$ec = $p.ExitCode
Write-Host "msiexec install exit code: $ec"
if ($ec -ne 0 -and $ec -ne 3010) { throw "MSI install FAILED with exit $ec" }

foreach ($tip in $tips) {
  if (-not (Test-Path $tip)) { throw "TIP profile key absent after silent install: $tip" }
}
Write-Host 'TIP keys registered'

$lmdir = Join-Path ${env:ProgramFiles} 'Avro Keyboard\data\lm'
$lmfiles = 'unigram.fst','succ.fst','bigram.fst','manifest.txt','ATTRIBUTION.txt'
foreach ($f in $lmfiles) {
  if (-not (Test-Path (Join-Path $lmdir $f))) { throw "LM pack file absent after silent install: $f" }
}
Write-Host 'LM pack installed'

$pf = Join-Path ${env:ProgramFiles} 'Avro Keyboard'
$docs = 'LICENSE.md','THIRD-PARTY-NOTICES.md'
foreach ($f in $docs) {
  if (-not (Test-Path (Join-Path $pf $f))) { throw "license file absent after silent install: $f" }
}

$fontsdir = Join-Path $env:WINDIR 'Fonts'
foreach ($f in 'kalpurush.ttf','Siyamrupali.ttf') {
  if (-not (Test-Path (Join-Path $fontsdir $f))) { throw "font file absent after silent install: $f" }
}
$fontlicdir = Join-Path $pf 'data\fonts'
foreach ($f in 'Kalpurush-OFL.txt','SiyamRupali-gpl.txt') {
  if (-not (Test-Path (Join-Path $fontlicdir $f))) { throw "font license file absent after silent install: $f" }
  if (Test-Path (Join-Path $fontsdir $f)) { throw "font license file must not be in the Windows Fonts folder: $f" }
}

# #97: file PRESENCE is not registration - assert CurrentVersion\Fonts entries
$fontreg = 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Fonts'
$fontregs = @(@('Kalpurush (TrueType)','kalpurush.ttf'), @('Siyam Rupali (TrueType)','Siyamrupali.ttf'))
foreach ($pair in $fontregs) {
  $v = (Get-ItemProperty $fontreg -Name $pair[0] -ErrorAction SilentlyContinue).($pair[0])
  if (-not $v) { throw "font REGISTRATION absent after install: registry value '$($pair[0])' missing" }
  if ($v -notlike "*$($pair[1])*") { throw "font registration data mismatch: '$($pair[0])' = $v" }
}
Write-Host 'font REGISTRATION asserted (CurrentVersion\Fonts entries)'

# #130: the en-US (0x0409) fallback profile is INTENTIONAL (the IME's own
# Latin mode) - pin its presence, and verify the Bangla description via
# codepoints (reg.exe OEM codepage renders Bangla as '?' - display artifact).
$enProfile = Join-Path 'HKLM:\SOFTWARE\Microsoft\CTF\TIP\{48E0917F-240B-4786-B6DF-9C20736E73E8}\LanguageProfile\0x00000409' '{5F7B3C1D-9E42-4A81-8C0D-6A2B4E5F7C90}'
if (-not (Test-Path $enProfile)) { throw 'en-US fallback profile key absent after install (#130)' }
# #89: pin the other half of the machine-wide registration so the uninstall
# absence check below cannot pass vacuously if DllRegisterServer regresses.
if (-not (Test-Path 'HKLM:\SOFTWARE\Classes\CLSID\{48E0917F-240B-4786-B6DF-9C20736E73E8}\InprocServer32')) { throw 'CLSID/InprocServer32 registration absent after install (#89)' }
$bnProfile = 'HKLM:\SOFTWARE\Microsoft\CTF\TIP\{48E0917F-240B-4786-B6DF-9C20736E73E8}\LanguageProfile\0x00000845\{9A808248-44DC-43D6-B384-0005C5626714}'
$desc = (Get-ItemProperty $bnProfile).Description
$cp = ($desc.ToCharArray() | ForEach-Object { 'U+{0:X4}' -f [int]$_ }) -join ' '
if ($cp -notlike '*U+0985*') { throw "profile Description is not Bangla (codepoints: $cp) (#130)" }
Write-Host "profile Description Bangla asserted (codepoints $cp)"

# #132: the WinUI settings app ships under config\ - assert presence.
# (Its --selftest needs the Windows App SDK runtime, which the Burn bundle's
# chain installs - that selftest belongs to the bundle acceptance test, not
# this bare-MSI round-trip.)
$cfgexe = Join-Path $pf 'config\AvroKeyboardConfig.exe'
if (-not (Test-Path $cfgexe)) { throw 'config app exe absent after install (#132)' }
$cfgVer = (Get-Item $cfgexe).VersionInfo.FileVersion
if ($cfgVer -ne $ver) { throw "config app FileVersion is $cfgVer - expected $ver (it carries the full version)" }
Write-Host "config app FileVersion $cfgVer (full $ver); runtime-dependent exe, selftest runs at bundle acceptance"

Write-Host 'fonts + licenses asserted'

# ---- uninstall + absence asserts ----
# Resolve the live product from the Add/Remove Programs key (DisplayName
# "Avro Keyboard for Windows"). The standard per-machine location is
# SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall - the
# "Windows NT\CurrentVersion" key is a legacy alias that is absent on many
# machines. Both the 64-bit and the Wow6432Node (32-bit) views are queried.
$uninstKeys = @(
  'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\*',
  'HKLM:\SOFTWARE\Wow6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*'
)
$installed = Get-ItemProperty $uninstKeys -ErrorAction SilentlyContinue |
  Where-Object { $_.DisplayName -like 'Avro Keyboard for Windows*' } |
  Select-Object -First 1
if (-not $installed -or -not $installed.PSChildName) {
  throw 'cannot resolve installed Avro Keyboard ProductCode from HKLM Uninstall'
}
$productCode = $installed.PSChildName
Write-Host "uninstall ProductCode: $productCode"
$p2 = Start-Process msiexec -Wait -PassThru -ArgumentList '/x', $productCode, '/qn', '/norestart'
$ec2 = $p2.ExitCode
Write-Host "msiexec uninstall exit code: $ec2"
if ($ec2 -ne 0 -and $ec2 -ne 3010) { throw "MSI uninstall FAILED with exit $ec2" }

foreach ($tip in $tips) {
  if (Test-Path $tip) { throw "TIP profile key still present after silent uninstall: $tip" }
}
# #89: the machine-wide TIP registration (regsvr32-written) must be gone too -
# declarative RemoveRegistryKey rows in the TsfDll component remove both trees.
$ctfRoot = 'HKLM:\SOFTWARE\Microsoft\CTF\TIP\{48E0917F-240B-4786-B6DF-9C20736E73E8}'
$clsidRoot = 'HKLM:\SOFTWARE\Classes\CLSID\{48E0917F-240B-4786-B6DF-9C20736E73E8}'
if (Test-Path $ctfRoot) { throw "CTF\TIP registration still present after silent uninstall: $ctfRoot (#89)" }
if (Test-Path $clsidRoot) { throw "CLSID registration still present after silent uninstall: $clsidRoot (#89)" }
if (-not (Test-Path 'HKLM:\SOFTWARE\Microsoft\CTF\TIP')) { throw 'parent CTF\TIP key missing - the removal must not widen beyond the product key (#89)' }
if (-not (Test-Path 'HKLM:\SOFTWARE\Classes\CLSID')) { throw 'parent Classes\CLSID key missing - the removal must not widen beyond the product key (#89)' }
Write-Host 'TIP registration removed (CTF\TIP + CLSID trees, parents intact)'
foreach ($f in $lmfiles) {
  if (Test-Path (Join-Path $lmdir $f)) { throw "LM pack file still present after silent uninstall: $f" }
}
foreach ($f in $docs) {
  if (Test-Path (Join-Path $pf $f)) { throw "license file still present after silent uninstall: $f" }
}
foreach ($f in 'kalpurush.ttf','Siyamrupali.ttf') {
  if (Test-Path (Join-Path $fontsdir $f)) { throw "font file still present after silent uninstall: $f" }
}
foreach ($f in 'Kalpurush-OFL.txt','SiyamRupali-gpl.txt') {
  if (Test-Path (Join-Path $fontlicdir $f)) { throw "font license still present after silent uninstall: $f" }
}
foreach ($pair in $fontregs) {
  if (Get-ItemProperty $fontreg -Name $pair[0] -ErrorAction SilentlyContinue) { throw "font REGISTRATION still present after silent uninstall: '$($pair[0])'" }
}
if (Test-Path $enProfile) { throw 'en-US fallback profile key still present after silent uninstall (#130)' }
if (Test-Path (Join-Path $pf 'config\AvroKeyboardConfig.exe')) { throw 'config app exe still present after silent uninstall (#132)' }
Write-Host 'silent round-trip OK'
Stop-Transcript

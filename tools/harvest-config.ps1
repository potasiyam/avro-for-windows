# Harvests the NativeAOT WinUI settings app publish folder into a
# WiX ComponentGroup fragment (one Component per file, Guid='*'), skipping
# .pdb dev artifacts. Generated at BUILD time - the fragment is never
# committed because the publish file set changes with every WinAppSDK bump.
# Source paths are emitted as $(var.ConfigPublishDir)\<rel> - build-msi.ps1
# passes that preprocessor var to `wix build`.
# Usage: powershell -NoProfile -ExecutionPolicy Bypass -File tools\harvest-config.ps1 ^
#          -PublishDir crates\config-winui\publish-slim ^
#          -OutFile crates\installer\wix\ConfigApp.wxs
param(
  [Parameter(Mandatory = $true)][string]$PublishDir,
  [Parameter(Mandatory = $true)][string]$OutFile
)
$ErrorActionPreference = 'Stop'
if (-not (Test-Path $PublishDir)) { Write-Error "publish dir missing: $PublishDir"; exit 1 }

$files = Get-ChildItem $PublishDir -Recurse -File | Where-Object { $_.Extension -ne '.pdb' }
if (-not ($files | Where-Object { $_.Name -eq 'AvroKeyboardConfig.exe' })) {
  Write-Error 'AvroKeyboardConfig.exe missing from publish output'; exit 1
}
# The app P/Invokes this shim from beside its exe; harvesting a publish dir
# without it would ship a settings app with no live phonetic engine.
if (-not ($files | Where-Object { $_.Name -eq 'parser_capi.dll' })) {
  Write-Error 'parser_capi.dll missing from publish output - copy the parser-capi cdylib in before harvesting'; exit 1
}
$publishFull = (Get-Item $PublishDir).FullName

function WixId([string]$rel) {
  $san = ($rel -replace '[^A-Za-z0-9_.]', '_')
  return "CfgFile_$san"
}

$lines = @()
$lines += '<?xml version="1.0" encoding="utf-8"?>'
$lines += '<!-- GENERATED at build time by tools/harvest-config.ps1 - do not edit or commit. -->'
$lines += '<Wix xmlns="http://wixtoolset.org/schemas/v4/wxs">'
$lines += '  <Fragment>'
$lines += '    <ComponentGroup Id="ConfigAppComponents">'
foreach ($f in ($files | Sort-Object FullName)) {
  $rel = $f.FullName.Substring($publishFull.Length).TrimStart('\')
  $id = WixId $rel
  # single known subdir (Assets); anything new must be added here + main.wxs
  if ($rel -like 'Assets\*') {
    $dirRef = 'CONFIGASSETS'
    $relFile = $rel.Substring('Assets\'.Length)
  } elseif ($rel -notlike '*\*') {
    $dirRef = 'CONFIGFOLDER'
    $relFile = $rel
  } else {
    Write-Error "unexpected subdir in publish output: $rel - add it to harvest-config.ps1 + main.wxs"; exit 1
  }
  $lines += "    <Component Id=`"$id`" Directory=`"$dirRef`" Guid=`"*`">"
  $lines += "      <File Id=`"$($id)_F`" Name=`"$relFile`" Source=`"`$(var.ConfigPublishDir)/$($rel.Replace('\', '/'))`"/>"
  $lines += '      </Component>'
}
$lines += '    </ComponentGroup>'
$lines += '  </Fragment>'
$lines += '</Wix>'
$lines | Set-Content -Path $OutFile -Encoding UTF8
Write-Host "harvested $($files.Count) files -> $OutFile"

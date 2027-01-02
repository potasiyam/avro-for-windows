# tools/tests/test-setup-icon-assert.ps1 - plain PowerShell test runner (NO
# Pester) for the #151/#159 setup-window icon assert block in
# tools/build-setup.ps1. The block is EXTRACTED from the real script (never
# copied): the lines from '# #151/#159: the setup window icon' up to (not
# including) '# license RTF:'. Each case builds a fixture repo tree mirroring
# the real layout (crates\installer\wix + assets), seeded from the REAL
# setup-bundle.wxs, setup-theme.xml and avro-ink.ico, applies one mutation,
# and runs prelude + extracted block + 'exit 0' in a child powershell.exe.
# The prelude pins $ErrorActionPreference='Continue' - build-setup.ps1 runs
# with Continue, and the $null fail-open only reproduces under it.
# Cases (expected exit code):
#   baseline (real files unmutated)                                    -> 0
#   BA Payload Name renamed (avro-ink.ico -> renamed.ico)              -> 1
#   Payload SourceFile = same-leaf copy in another dir                 -> 1
#   theme Window IconFile renamed                                     -> 1
#   Bundle IconSourceFile attribute removed                            -> 1
#   theme ThemeFile points at a missing file                           -> 1
#   assets\avro-ink.ico deleted                                        -> 1
#   all three paths malformed ('|' is invalid to GetFullPath)          -> 1
#   zero-byte assets\avro-ink.ico                                      -> 1
#   XML comment in wxs/theme mentioning IconFile/Payload attributes    -> 0
#   second Window element WITHOUT IconFile in the theme                -> 0
#   second BA Payload with a DIFFERENT name                            -> 0
# Temp root: $env:AVRO_TEST_TMP overrides; fallback is the machine temp dir.
# Usage:
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools\tests\test-setup-icon-assert.ps1 [-Keep]
param([switch]$Keep)
$ErrorActionPreference = 'Stop'

$repoRoot = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$buildSetup = Join-Path $repoRoot 'tools\build-setup.ps1'
$realWxs = Join-Path $repoRoot 'crates\installer\wix\setup-bundle.wxs'
$realTheme = Join-Path $repoRoot 'crates\installer\wix\setup-theme.xml'
$realAsset = Join-Path $repoRoot 'assets\avro-ink.ico'

$script:pass = 0
$script:fail = 0
function Check {
  param([string]$Name, [bool]$Ok, [string]$Detail = '')
  if ($Ok) {
    $script:pass++
    Write-Host ('PASS ' + $Name)
  } else {
    $script:fail++
    Write-Host ('FAIL ' + $Name + ($(if ($Detail) { '  [' + $Detail + ']' } else { '' })))
  }
}

foreach ($required in @($buildSetup, $realWxs, $realTheme, $realAsset)) {
  if (-not (Test-Path -LiteralPath $required)) {
    Write-Error ('required file missing: ' + $required)
    exit 1
  }
}

# --- extract the icon-assert block from the REAL build-setup.ps1 ---
$lines = [System.IO.File]::ReadAllLines($buildSetup)
$start = -1
$end = -1
for ($i = 0; $i -lt $lines.Count; $i++) {
  if ($start -lt 0 -and $lines[$i].StartsWith('# #151/#159: the setup window icon')) { $start = $i; continue }
  if ($start -ge 0 -and $lines[$i].StartsWith('# license RTF:')) { $end = $i; break }
}
if ($start -lt 0 -or $end -lt 0 -or $end -le $start) {
  Write-Error 'cannot extract the icon-assert block: marker comment missing or out of order in tools\build-setup.ps1'
  exit 1
}
$block = ($lines[$start..($end - 1)] -join "`r`n")
# If the extraction ever drifts onto the wrong lines, every case below would
# pass vacuously - assert the block really is the one with the assert.
Check 'extracted block contains the icon assert (GetFullPath + payloadPath)' (($block -match '\$payloadPath') -and ($block -match 'GetFullPath'))

# --- helpers ---
function Quote { param([string]$s) "'" + $s.Replace("'", "''") + "'" }
function Read-Text { param([string]$Path) [System.IO.File]::ReadAllText($Path) }
function Write-Text {
  param([string]$Path, [string]$Text)
  # UTF-8 WITH BOM: PS 5.1 -File decodes a BOM-less .ps1 as ANSI.
  [System.IO.File]::WriteAllText($Path, $Text, (New-Object System.Text.UTF8Encoding($true)))
}

# --- temp root: env override with a local fallback, GUID-isolated ---
$tmpBase = $env:AVRO_TEST_TMP
if (-not $tmpBase) {
  $tmpBase = [System.IO.Path]::GetTempPath()
}
$runDir = Join-Path $tmpBase ('avro-setup-icon-tests-' + [guid]::NewGuid().ToString('N'))
[void][System.IO.Directory]::CreateDirectory($runDir)
Write-Host ('test run dir: ' + $runDir)

function Invoke-Case {
  param([string]$Name, [int]$Expected, [scriptblock]$Mutate = $null)
  $caseDir = Join-Path $runDir $Name
  $repoDir = Join-Path $caseDir 'repo'
  $wixDir = Join-Path $repoDir 'crates\installer\wix'
  $assetDir = Join-Path $repoDir 'assets'
  [void][System.IO.Directory]::CreateDirectory($wixDir)
  [void][System.IO.Directory]::CreateDirectory($assetDir)
  $wxsPath = Join-Path $wixDir 'setup-bundle.wxs'
  $themePath = Join-Path $wixDir 'setup-theme.xml'
  $assetPath = Join-Path $assetDir 'avro-ink.ico'
  Copy-Item -LiteralPath $realWxs -Destination $wxsPath
  Copy-Item -LiteralPath $realTheme -Destination $themePath
  Copy-Item -LiteralPath $realAsset -Destination $assetPath
  if ($Mutate) { & $Mutate $wxsPath $themePath $assetPath }

  $runner = Join-Path $caseDir 'runner.ps1'
  $prelude = @(
    '$ErrorActionPreference = ''Continue'''
    ('$repo = ' + (Quote $repoDir))
    ('$wxs = Get-Content -Raw -LiteralPath ' + (Quote $wxsPath))
  ) -join "`r`n"
  Write-Text $runner ($prelude + "`r`n" + $block + "`r`n" + 'exit 0' + "`r`n")

  $prev = $ErrorActionPreference
  $ErrorActionPreference = 'Continue'
  $text = (& powershell -NoProfile -ExecutionPolicy Bypass -File $runner 2>&1 | Out-String)
  $code = $LASTEXITCODE
  $ErrorActionPreference = $prev

  $detail = ''
  if ($code -ne $Expected) {
    $firstError = @($text -split "`r?`n" | Where-Object { $_ -match '\S' } | Select-Object -First 1)
    $detail = 'expected exit ' + $Expected + ', got ' + $code
    if ($firstError.Count -and $firstError[0]) { $detail += '; ' + $firstError[0] }
  }
  Check $Name ($code -eq $Expected) $detail
}

# --- the probe matrix ---
Invoke-Case -Name 'baseline' -Expected 0

Invoke-Case -Name 'payload-name-renamed' -Expected 1 -Mutate {
  param($w, $t, $a)
  Write-Text $w ((Read-Text $w) -replace '(<Payload\b[^>]*\bName=")[^"]*(")', '${1}renamed.ico${2}')
}

Invoke-Case -Name 'payload-sourcefile-other-dir' -Expected 1 -Mutate {
  param($w, $t, $a)
  $other = Join-Path (Split-Path -Parent $w) 'other'
  [void][System.IO.Directory]::CreateDirectory($other)
  Copy-Item -LiteralPath $a -Destination (Join-Path $other 'avro-ink.ico')
  Write-Text $w ((Read-Text $w) -replace '(<Payload\b[^>]*\bSourceFile=")[^"]*(")', '${1}other/avro-ink.ico${2}')
}

Invoke-Case -Name 'theme-window-iconfile-renamed' -Expected 1 -Mutate {
  param($w, $t, $a)
  Write-Text $t ((Read-Text $t) -replace 'IconFile="avro-ink\.ico"', 'IconFile="renamed.ico"')
}

Invoke-Case -Name 'bundle-iconsourcefile-removed' -Expected 1 -Mutate {
  param($w, $t, $a)
  Write-Text $w ((Read-Text $w) -replace 'IconSourceFile="[^"]*"', '')
}

Invoke-Case -Name 'theme-file-missing' -Expected 1 -Mutate {
  param($w, $t, $a)
  Write-Text $w ((Read-Text $w) -replace 'ThemeFile="setup-theme\.xml"', 'ThemeFile="missing-theme.xml"')
}

Invoke-Case -Name 'asset-deleted' -Expected 1 -Mutate {
  param($w, $t, $a)
  Remove-Item -LiteralPath $a -Force
}

Invoke-Case -Name 'all-paths-malformed' -Expected 1 -Mutate {
  param($w, $t, $a)
  Write-Text $t ((Read-Text $t) -replace 'IconFile="avro-ink\.ico"', 'IconFile="a|b.ico"')
  $txt = Read-Text $w
  $txt = $txt -replace '(<Payload\b[^>]*\bName=")[^"]*(")', '${1}a|b.ico${2}'
  $txt = $txt -replace '(<Payload\b[^>]*\bSourceFile=")[^"]*(")', '${1}e|f.ico${2}'
  $txt = $txt -replace 'IconSourceFile="[^"]*"', 'IconSourceFile="c|d.ico"'
  Write-Text $w $txt
}

Invoke-Case -Name 'zero-byte-asset' -Expected 1 -Mutate {
  param($w, $t, $a)
  [System.IO.File]::WriteAllBytes($a, (New-Object 'byte[]' 0))
}

Invoke-Case -Name 'xml-comments-mention-attrs' -Expected 0 -Mutate {
  param($w, $t, $a)
  $txt = Read-Text $w
  $txt = $txt -replace '</BootstrapperApplication>', ('<!-- IconFile="bogus.ico" Payload Name="bogus.ico" SourceFile="nope.ico" IconSourceFile="nope.ico" -->' + "`r`n    </BootstrapperApplication>")
  Write-Text $w $txt
  $tt = Read-Text $t
  $tt = $tt -replace '</Window>', ('<!-- IconFile="bogus.ico" Payload Name="bogus.ico" -->' + "`r`n    </Window>")
  Write-Text $t $tt
}

Invoke-Case -Name 'second-window-without-icon' -Expected 0 -Mutate {
  param($w, $t, $a)
  Write-Text $t ((Read-Text $t) -replace '</Theme>', ('<Window Width="320" Height="200" Caption="second window" />' + "`r`n" + '</Theme>'))
}

Invoke-Case -Name 'second-payload-different-name' -Expected 0 -Mutate {
  param($w, $t, $a)
  Write-Text $w ((Read-Text $w) -replace '</BootstrapperApplication>', ('<Payload Name="extra.ico" SourceFile="../../../assets/avro-ink.ico" Compressed="yes" />' + "`r`n" + '    </BootstrapperApplication>'))
}

Write-Host ('RESULT pass=' + $script:pass + ' fail=' + $script:fail)
if (-not $Keep) {
  try { Remove-Item -LiteralPath $runDir -Recurse -Force -ErrorAction SilentlyContinue } catch {}
}
if ($script:fail -gt 0) { exit 1 }
exit 0

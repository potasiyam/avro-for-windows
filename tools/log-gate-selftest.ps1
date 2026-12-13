# Fixture self-test for tools/log-gate.ps1 (issue #46).
#
# The log gate is the project's load-bearing privacy check, so its own logic
# gets a red-first test: a branch string (the else arm of `probe(if c { "A" }
# else { "B" })`) used to be invisible to the gate because only the FIRST
# literal of a call was audited. Each stage below builds a throw-away fixture
# repo and asserts the gate's exit code and message.
#
# Usage: pwsh -File tools/log-gate-selftest.ps1   (CI runs it next to the gate)
$ErrorActionPreference = 'Stop'

$gate = Join-Path $PSScriptRoot 'log-gate.ps1'
$exe = Join-Path $PSHOME $(if ($PSVersionTable.PSEdition -eq 'Core') { 'pwsh' } else { 'powershell.exe' })
$root = Join-Path ([System.IO.Path]::GetTempPath()) ('log-gate-selftest-' + [guid]::NewGuid().ToString('N'))
$failures = 0

function Invoke-Gate([string]$fixture) {
  $out = & $exe -NoProfile -ExecutionPolicy Bypass -File $gate -Repo $fixture | Out-String
  return [pscustomobject]@{ Code = $LASTEXITCODE; Out = $out }
}

function Assert([string]$name, [bool]$cond, [string]$detail) {
  if ($cond) { Write-Host "ok   $name" }
  else { Write-Host "FAIL $name :: $detail"; $script:failures++ }
}

function New-Fixture([string]$src, [string[]]$allowlist) {
  $fx = Join-Path $root ([guid]::NewGuid().ToString('N'))
  New-Item -ItemType Directory -Force (Join-Path $fx 'crates/fixture/src') | Out-Null
  New-Item -ItemType Directory -Force (Join-Path $fx 'tools') | Out-Null
  if ($src) {
    Set-Content -Path (Join-Path $fx 'crates/fixture/src/lib.rs') -Value $src -Encoding ascii
  }
  Set-Content -Path (Join-Path $fx 'tools/log-allowlist.txt') -Value $allowlist -Encoding ascii
  return $fx
}

$srcStatic = @'
fn fixture(ok: bool) {
    probe(if ok { "branched ok" } else { "else branch missing" });
    crate::alog!("first {}", "second literal");
    probe("plain allowed");
}

#[cfg(test)]
mod tests {
    fn t() { probe("inside test"); }
}
'@
$srcDynamic = $srcStatic + "`n" + @'
fn dynamic(d: &str) {
    probe(d);
}
'@
$allowBranch = @('branched ok', 'first {}', 'second literal', 'plain allowed')
$allowSecond = @('branched ok', 'else branch missing', 'first {}', 'plain allowed')
$all = @('branched ok', 'else branch missing', 'first {}', 'second literal', 'plain allowed')

try {
  # A: a missing ELSE-BRANCH string must fail the gate (the #46 false negative).
  $r = Invoke-Gate (New-Fixture $srcStatic $allowBranch)
  Assert 'else-branch literal is audited' ($r.Code -eq 1 -and $r.Out -match 'else branch missing') "code=$($r.Code) out=$($r.Out)"
  # ...and the allowlisted branch string is not reported.
  Assert 'allowlisted branch literal not reported' (-not ($r.Out -match 'branched ok')) $r.Out

  # B: a SECOND literal in one call must be audited too.
  $r = Invoke-Gate (New-Fixture $srcStatic $allowSecond)
  Assert 'second literal in a call is audited' ($r.Code -eq 1 -and $r.Out -match 'second literal') "code=$($r.Code) out=$($r.Out)"

  # C: complete allowlist -> pass, and the cfg(test) string stays out of scope.
  $r = Invoke-Gate (New-Fixture $srcStatic $all)
  Assert 'complete allowlist passes' ($r.Code -eq 0) "code=$($r.Code) out=$($r.Out)"
  Assert 'test-module literal is skipped' (-not ($r.Out -match 'inside test')) $r.Out

  # D: a call with no literal format string still fails.
  $r = Invoke-Gate (New-Fixture $srcDynamic $all)
  Assert 'non-literal call fails' ($r.Code -eq 1 -and $r.Out -match 'without a literal format string') "code=$($r.Code) out=$($r.Out)"

  # E: an empty scan fails closed (broken filter must never pass vacuously).
  $r = Invoke-Gate (New-Fixture '' $all)
  Assert 'empty scan fails closed' ($r.Code -eq 1 -and $r.Out -match 'scanned 0 files') "code=$($r.Code) out=$($r.Out)"
}
finally {
  Remove-Item -Recurse -Force $root -ErrorAction SilentlyContinue
}

if ($failures -gt 0) { Write-Host "$failures self-test failure(s)"; exit 1 }
Write-Host 'PASS: log-gate self-test.'
exit 0

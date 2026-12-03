# Regenerate THIRD-PARTY-NOTICES.md: full license texts for the
# statically linked crates in AvroKeyboardHost.exe + AvroKeyboard.dll, via
# cargo-about (config: about.toml, template: about.hbs, both committed).
#
# Fail-open WITHOUT cargo-about: warn and keep the committed copy (a fresh
# clone must still be able to build the MSI — CI ships the committed file);
# any cargo-about failure WITH it installed fails the build (fail-closed).
#
# Usage: powershell -NoProfile -ExecutionPolicy Bypass -File tools\make-notices.ps1
#
# Issue #64 (notices freshness): with -CheckDrift the script FAILS CLOSED —
# cargo-about is REQUIRED (an absent tool is an error, not a warn-and-skip)
# and a regenerated output that differs from the committed
# THIRD-PARTY-NOTICES.md fails with a git-diff hint; the committed file is
# never rewritten. CI (ci.yml "notices freshness" job) runs exactly this so
# a dependency bump without a notices regen cannot merge silently.
param([switch]$CheckDrift)
$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
$out = Join-Path $repo 'THIRD-PARTY-NOTICES.md'
$cargoAbout = (Get-Command cargo-about -ErrorAction SilentlyContinue).Source
if (-not $cargoAbout) {
  $cargoAbout = "$env:USERPROFILE\.cargo\bin\cargo-about.exe"
  if (-not (Test-Path $cargoAbout)) {
    if ($CheckDrift) {
      throw 'cargo-about not installed — drift check cannot run (install: cargo install cargo-about --locked --features cli)'
    }
    Write-Warning 'cargo-about not installed — keeping committed THIRD-PARTY-NOTICES.md (install: cargo install cargo-about --locked --features cli)'
    return
  }
}

# cargo-about has a built-in --output-file (byte-accurate UTF-8, immune to
# the PS string pipeline — it even refuses PS redirection by design). Use it.
$tmp = Join-Path $env:TEMP ("avro-notices-" + [guid]::NewGuid().ToString('N') + '.md')
Push-Location $repo
try {
  & $cargoAbout generate (Join-Path $repo 'about.hbs') --output-file $tmp
  if ($LASTEXITCODE -ne 0) { throw "cargo about generate failed (exit $LASTEXITCODE)" }
} finally { Pop-Location }

try {
  $text = [System.IO.File]::ReadAllText($tmp, [System.Text.Encoding]::UTF8)
  # Normalize to LF: the handlebars template's own literal newlines leak
  # into the output with whatever EOL the working copy of about.hbs has
  # (autocrlf CRLF vs LF) — without this the output differs per clone.
  $text = $text.Replace([string][char]13 + [string][char]10, [string][char]10)
  if ($text.Length -lt 2000) { throw 'notices suspiciously small' }
  if ($text -notmatch 'MIT License') { throw 'notices missing MIT section' }
  if ($text -notmatch 'Apache License') { throw 'notices missing Apache section' }
  # 41-F2 QA: double-stash {{text}} HTML-escapes the license bodies
  # (&quot;/&amp;/&#x27;/&lt;/&gt;/&#x3D;) — the shipped notices must be the
  # VERBATIM texts, so about.hbs emits them via the triple stash {{{text}}}.
  # Escaped output = broken template = fail the build.
  if ($text -match '&quot;|&amp;|&lt;|&gt;|&#x') { throw 'notices contain HTML-escaped entities — about.hbs must emit license text via {{{text}}}' }
  if ($CheckDrift) {
    $committed = [System.IO.File]::ReadAllText($out, [System.Text.Encoding]::UTF8)
    # Same LF normalization as the generated text — autocrlf clones keep the
    # working copy as CRLF, and EOL noise must not read as content drift.
    $committed = $committed.Replace([string][char]13 + [string][char]10, [string][char]10)
    if ($committed -ne $text) {
      throw ('THIRD-PARTY-NOTICES.md is STALE: cargo-about output differs from the committed copy. ' +
        'Run: powershell -NoProfile -ExecutionPolicy Bypass -File tools\make-notices.ps1  (then commit the regenerated file). ' +
        "Committed $($committed.Length) chars vs generated $($text.Length) chars.")
    }
    Write-Host 'THIRD-PARTY-NOTICES.md freshness check: cargo-about output matches the committed copy.'
    return
  }
  [System.IO.File]::WriteAllText($out, $text, [System.Text.UTF8Encoding]::new($false))
} finally {
  Remove-Item $tmp -ErrorAction SilentlyContinue
}
Write-Host "THIRD-PARTY-NOTICES.md regenerated: $out ($((Get-Item $out).Length) bytes)"

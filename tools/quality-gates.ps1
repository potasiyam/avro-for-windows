# One entry point for the repo's quality gates (#108): fmt + clippy + the
# fast-tier tests. fmt and tests are ENFORCED (script exits non-zero).
#   - fmt: the workspace format pass landed (08807ea; the 3 merge-residue
#     hunks from the #105-#107 fixes were formatted in the repair PR) - the
#     tree is rustfmt-clean. Keep it that way: run `cargo fmt --all` on the
#     files you touch before committing.
#   - clippy: report-only until its cleanup lands (#108). Measured on main
#     after the #103 merge: 111 warnings + 2 errors (both
#     clippy::not_unsafe_ptr_arg_deref in crates/parser-capi/src/lib.rs).
#     After cleanup, flip to: cargo clippy --workspace --all-targets -- -D warnings
$ErrorActionPreference = 'Continue'
$fail = 0

Write-Host '== cargo fmt --all -- --check (enforced) =='
cargo fmt --all -- --check
if ($LASTEXITCODE -ne 0) {
  Write-Error 'fmt: diffs found - run `cargo fmt --all` (the workspace is rustfmt-clean; format what you touch)'
  $fail++
}

Write-Host '== cargo clippy --workspace --all-targets (report-only until the #108 cleanup) =='
$clippyOut = cargo clippy --workspace --all-targets 2>&1 | Out-String
$clippyOut
if ($LASTEXITCODE -ne 0) {
  Write-Host "clippy: non-zero exit - not yet gating; cleanup tracked in #108"
  $clippyOut -split "`n" | Where-Object { $_ -match '^error' } |
    Select-Object -First 3 | ForEach-Object { Write-Host "  $_" }
  Write-Host '  (note: on a non-Windows box a non-zero exit can be a windows-* crate compile failure, not lints)'
}

Write-Host '== tools\test-all.ps1 (enforced) =='
& "$PSScriptRoot\test-all.ps1"
if ($LASTEXITCODE -ne 0) {
  Write-Error 'tests failed'
  $fail++
}

Write-Host '== README claims vs pinned reality (#117) =='
$root = Join-Path $PSScriptRoot '..'
$readme = Get-Content (Join-Path $root 'README.md') -Raw
$toolchainPin = (Select-String -Path (Join-Path $root 'rust-toolchain.toml') -Pattern '^\s*channel\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
if ($readme -notmatch [regex]::Escape($toolchainPin)) {
  Write-Error "README: does not state the pinned toolchain '$toolchainPin' (rust-toolchain.toml)"
  $fail++
}
$wsVersion = [regex]::Match((Get-Content (Join-Path $root 'Cargo.toml') -Raw), '(?ms)\[workspace\.package\].*?^\s*version\s*=\s*"([^"]+)"').Groups[1].Value
if ($readme -notmatch [regex]::Escape("AvroKeyboard-$wsVersion.msi")) {
  Write-Error "README: MSI filename does not match workspace version $wsVersion (expect AvroKeyboard-$wsVersion.msi)"
  $fail++
}

Write-Host '== tools\check-doc-links.ps1 (enforced, #128 PR2) =='
& "$PSScriptRoot\check-doc-links.ps1"
if ($LASTEXITCODE -ne 0) {
  Write-Error 'check-doc-links: broken or unmapped link (see BAD lines above)'
  $fail++
}

Write-Host '== tools\check-directives.ps1 (enforced, #128 PR3 ledger) =='
& "$PSScriptRoot\check-directives.ps1"
if ($LASTEXITCODE -ne 0) {
  Write-Error 'check-directives: a pinned directive was lost or a stale claim returned'
  $fail++
}

if ($fail -gt 0) { exit 1 }
Write-Host 'quality gates: PASS (fmt + tests + README claims + doc links + directives enforced; clippy report-only until #108 cleanup)'
exit 0

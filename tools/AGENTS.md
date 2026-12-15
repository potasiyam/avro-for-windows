# AGENTS.md — tools/ and .github/workflows (build, gates, release)

Nearest-file-wins context for `tools/*.ps1` and the workflow YAMLs. Project-wide rules: root `AGENTS.md`; installer/WiX specifics: `crates/installer/AGENTS.md`.

## Release pipeline invariants

- **WiX PINNED to v6.0.2** (tool AND UI/Util extensions): `wix extension add` resolves to newest, which the v6 CLI cannot load (WIX6101), and v7 needs the OSMF EULA (WIX7015) — a legal/fee-bearing acceptance that must never be an accident. Unpinned broke the `msi` job twice.
- Build **from `crates\installer\wix`** — relative `Source` paths resolve against the build CWD, not the .wxs — with the pinned extensions installed first: `wix extension add -g WixToolset.UI.wixext/6.0.2` + `wix extension add -g WixToolset.Util.wixext/6.0.2`; then `wix.exe build main.wxs ConfigApp.wxs -o ... -arch x64 -ext WixToolset.UI.wixext -ext WixToolset.Util.wixext -pdbtype none -d "Version=<ver>" -d "ConfigPublishDir=<publish dir>"` (both sources; `ConfigApp.wxs` is harvested by `build-msi.ps1`). `.wxs` is `encoding='utf-8'`; NOT cargo-wix.
- **Every location-pinning assert must move in the SAME change as the `main.wxs` edit** (the `release.yml` silent round-trip pins both halves).
- **Sequence MSI ops with `Start-Process -ArgumentList ... -Wait`** in the user's elevated console — PowerShell's `msiexec` returns IMMEDIATELY, so overlapping uninstall + install lets the uninstall's deferred `DllUnregisterServer` CA strip the registration the install just wrote. Verify live products via the WindowsInstaller COM API (`si.Products()`), not the ARP registry.
- **Uninstall by installed ProductCode** (`HKLM\...\Uninstall`, DisplayName "Avro Keyboard for Windows") + `msiexec /x {guid}` — uninstall-by-rebuilt-MSI fails silently with 1605 (each build regenerates the ProductCode).
- **A RUNNING config exe silently blocks its own MSI update** (locked image: MSI swaps the DLL but keeps the OLD `AvroKeyboardConfig.exe`; tests pass with a stale GUI — F15 trap). Kill it BEFORE installing/building, then verify on-disk size/timestamp + expected UI string bytes BEFORE telling the user to look.
- Only the two `.ttf` binaries go to `%WINDIR%\Fonts`; font LICENSE TEXTS install into `INSTALLFOLDER\data\fonts\` (#77).

## Gate entry points (fail-closed)

- `tools\quality-gates.ps1` — enforced fmt + `test-all.ps1` + README claims + `check-doc-links.ps1`; clippy is report-only in CI's ubuntu lint job (it cannot lint the Windows crates).
- `tools\check-agents-size.ps1` — repo-local chain cap (root + deepest AGENTS.md), not the Codex default; also asserts per-file budgets.
- `tools\check-doc-links.ps1` — Markdown links resolve in-repo or name a manifest avro-docs path; scans bare avro-docs URLs in source comments; **enforces the md allowlist** — the repo carries only the named instruction/readme/legal md files, no `docs/` directory (narrative docs live in the avro-docs repo).
- `tools\log-gate.ps1` — zero user-content paths in production logging.
- `tools\uat-setup-upgrade.ps1` — #49 Burn bundle upgrade UAT (pre-release -> stable / pre-release -> pre-release): elevated Sandbox/VM, asserts the ARP bundle transition plus cleanup, `-SelfTest` fixture mode; exits 0 only on PASS. Run it before a stable tag that follows a pre-release.
- Anything load-bearing must be a script EXIT CODE, not a model-evaluated "done" check.

## Script discipline (PowerShell 5.1)

- Pure ASCII/CRLF for scripts that must parse on 5.1; never rewrite UTF-8 sources via `Get-Content | Set-Content` or `-replace` (cp1252 double-encoding). Backticks inside double-quoted strings are escapes — use the Edit tool.
- Native tools write warnings to stderr; with `ErrorActionPreference=Stop` those become terminating errors — gate on explicit checks + exit codes instead.
- Verify the artifact, not the command exit code: grep for the expected new symbol, check the file isn't binary ("data"), and never let `2>/dev/null` hide a grep error on a file you know exists.
- Git Bash mangles single-slash flags: `taskkill //f //im <exe>`; verify with `tasklist | grep <exe>` after a kill that gates a rebuild.

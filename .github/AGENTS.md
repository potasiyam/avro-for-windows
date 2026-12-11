# AGENTS.md — .github (CI / release workflows)

Nearest-file-wins context for `.github/workflows/*.yml`. Project-wide rules: root `AGENTS.md`; build scripts: `tools/AGENTS.md`; WiX/MSI specifics: `crates/installer/AGENTS.md`.

## Release-job invariants (keep these inline — a pointer alone is not loaded in this subtree)

- **WiX is PINNED to v6.0.2** (tool + `WixToolset.UI.wixext/6.0.2` + `WixToolset.Util.wixext/6.0.2`): resolving to v7 needs the OSMF EULA (WIX7015) and the v6 CLI cannot load v7 extensions (WIX6101) — the `msi` job never built an MSI until the pin. Install the extensions by version first; build from `crates\installer\wix`.
- **Every location-pinning assert must move in the SAME change as the `main.wxs` edit** — the silent round-trip pins both halves. The config app is published and harvested with the FULL asset version (tag, for the About screen), while the TIP/host PEs and the MSI ProductVersion carry the base version.
- **Sequence MSI ops with `Start-Process -ArgumentList ... -Wait`** — plain PowerShell `msiexec` returns immediately, so a deferred `DllUnregisterServer` from an overlapping uninstall strips the fresh registration. Verify live products via the WindowsInstaller COM API (`si.Products()`), not the stale ARP registry.
- **Uninstall by installed ProductCode** (`HKLM\...\Uninstall`, DisplayName "Avro Keyboard for Windows"), `msiexec /x {guid}` — uninstall-by-rebuilt-MSI silently fails with 1605.
- **A RUNNING config exe blocks its own MSI update** (locked image, stale GUI — F15 trap): kill it before install; verify size/timestamp + expected UI string bytes before claiming freshness.
- Only the two `.ttf` binaries → `%WINDIR%\Fonts`; font license texts → `INSTALLFOLDER\data\fonts\` (#77).
- Gates are fail-closed exit codes: `tools/quality-gates.ps1`, `tools/check-agents-size.ps1`, `tools/check-doc-links.ps1` (also the md allowlist), `tools/check-directives.ps1`, `tools/log-gate.ps1`. Local gates are the day-to-day merge gate.
- **Trigger policy (2026-11-27, maintainer): Actions NEVER run per-commit.** Plain pushes (incl. main) trigger nothing; PRs run the minimal tier only (`ci.yml` ubuntu + `docs-guard.yml`); `ci-windows.yml` is workflow_dispatch (on-demand); the full pipeline runs only in `release.yml` on tags (+ dispatch rehearsal); `winget.yml` stays manual. Until billing recovers (#115) everything stays dark regardless.
- Release notes come from `.github/release-notes-template.md` (a workflow payload, not documentation — it sits here so release.yml reads it from its own subtree).
- **The arm64 pair attaches to a draft ONLY when the `arm64-install` job passed** on the `windows-11-arm` runner (installed PEs asserted 0xAA64 after install, #6). The release job `needs` it but its `if` keys on the `msi` job alone: an arm64 build or install failure downgrades to an x64-only draft with a warning and never blocks assembly.

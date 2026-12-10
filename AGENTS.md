# AGENTS.md — avro-for-windows

**TSF text service** (inproc COM DLL) port of the Bengali phonetic IME. Delphi ref: `I:\projects\Avro-Keyboard` (`clsEnglishToBangla.pas`, `clsE2BCharBased.pas`); 253 `self.cnv(` sites are a 1:1 port pinned by the 228-case `delphi_oracle.rs` golden test (bare `Cnv` only — guarded rules can break silently). Prefer targeted regression tests for guarded paths; suspect helper/TSF/environment before editing a rule — last resort.

> **Task tracking:** GitHub Project "Avro Keyboard — Dev Board". **This repo carries no plans/research/audit docs** — narratives live in the avro-docs repo; here, only the md files the allowlist gate names. History lives in git.

## Status

Implemented-features list: **PROJECT-STATUS.md** (stable; not a changelog). Standing directives: fresh-install `PhoneticMode` default = DICT (deliberate divergence) — never "fix" readers to CHAR (fails `absent_keys_use_defaults`); fixed layouts and Bijoy are dropped for good; the LM pack ships as one full sha256-pinned zip bundled by the MSI; distribution scope frozen 2026-11-20 (`AvroKeyboard.dll` + `AvroKeyboardHost.exe` + the WinUI settings app + fonts + engine data — new user-facing features need explicit approval; #170 settings-spawn is intentional).

## Layout

- `crates/tsf` — TSF service → `target\debug\AvroKeyboard.dll`; `crates/parser` — pure engine (`engine.rs` gate, `parser.rs` rules, `bangla.rs`, `autocorrect.rs`, `database.rs`); `crates/host` — Win32 tray + hotkey + activation-sink host (`main.rs`), no GUI framework → `AvroKeyboardHost.exe`.
- `crates/installer`, `crates/config`, `data` — setup/config payloads; `crates/config` = settings **backend library** only (no UI; strings → `crates/config-winui/tools/strings.rs`).
- `crates/parser-capi` — C ABI cdylib bridging the phonetic engine to the C# WinUI app.
- `crates/config-winui` — C# WinUI 3 **main UI** (`AvroKeyboardConfig.sln` = app + `Core/` + `Tests/`), tray-launched; ships in the MSI as a NativeAOT native exe (#157); `tools\build-setup.ps1` wraps the MSI in `AvroKeyboardSetup-<version>.exe` with the WinAppSDK 1.8 runtime installer.

## Commands (Windows PowerShell, from repo root)

```powershell
tools\build-winui.ps1  # kill app + build UI
tools\build-all.ps1    # preflight prereqs + cargo release + WinUI app + MSI bundle
tools\build-msi.ps1    # cargo release + WiX -> target\release\AvroKeyboard-<ver>.msi (-Version overrides; default = workspace version)
tools\release.ps1      # build-msi + sha256 + DRAFT GitHub release via gh CLI
tools\test-all.ps1     # fast tiers: parser + config-lib + tsf + WinUI Core tests
crates\config-winui\tools\uia-qa.ps1   # interactive UIA QA
```

Manual: `cargo build -p avro-keyboard` / `--release`; `cargo test -p avro-keyboard-parser` / `-p avro-keyboard-config` / `-p avro-keyboard` (tsf); `dotnet test crates\config-winui\Tests\AvroKeyboardConfig.Core.Tests.csproj`. Running the settings exe LOCKS its build output — tests pass with a STALE exe; `tools\build-winui.ps1` kills it first.

## Quality gates & conventions (#108)

- **Quality gates**: `tools\quality-gates.ps1` — fmt + clippy + fast-tier tests + doc gates; fmt (`cargo fmt --all -- --check`) + `tools\test-all.ps1` enforced; clippy report-only until #108 cleanup.
- **md allowlist (docs gate):** the repo keeps only the md files the allowlist in `tools\check-doc-links.ps1` names (root + 5 crate/worktree AGENTS.md, README, PROJECT-STATUS, LICENSE, the two THIRD-PARTY-NOTICES, `data/README.md`, `.github/release-notes-template.md`, `CODE_SIGNING_POLICY.md`, `SIGNPATH-APPLICATION.md`). Any other md — or a `docs/` directory — FAILS the gate. Plans/research/audits go to the avro-docs repo.
- **AGENTS.md size cap:** `tools\check-agents-size.ps1` asserts the COMBINED root→working-dir chain + per-file budgets. A capped reader silently loses overflow — never grow past a budget; shrink instead.
- **Toolchain/MSRV**: `rust-toolchain.toml` channel `1.97.1` — one exact compiler for dev/ci/release; rustup override resolves every cargo call (auto-installs). NEVER bump silently.
- **Commit convention**: `type(#issue): summary`, type ∈ {fix, feat, docs, chore, ci, test, revert}.

## Environment facts (critical)

- **Classic Avro Keyboard 5.6.0 installed** (`C:\Program Files (x86)\Avro Keyboard\`); its `HKCU\...\Run` auto-start is **removed** (it translates keystrokes independently of the TIP) — keep it OFF while testing.
- Registered TIP path: `HKLM\SOFTWARE\Classes\CLSID\{48e0917f-240b-4786-b6df-9c20736e73e8}\InprocServer32` → this clone's `target\release\AvroKeyboard.dll`; only a release build in THIS clone is live. A fresh host process (kill/reopen Notepad) picks up a rebuilt DLL.
- **Notepad holds the DLL; every TSF host also holds `data\Database.db3` + `data\lm` open — git writes to those paths FAIL.** Kill all `notepad.exe` (`taskkill //f //im notepad.exe`, double slashes in Git Bash; verify with `tasklist`); on "Access is denied" rename the DLL aside and rebuild.
- Parser data (`data\Database.db3`, `data\autodict.dct`) + two fonts **committed in-repo** (provenance: `data/README.md`); `data\lm` blobs uncommitted — the MSI fetches pinned `lm-pack-v1`. LM-dependent tests loud-skip without the pack (`require_real_lm!`).
- 2 benign linker warnings (snake-case cdylib + LNK4104) expected.
- Logs: `%TEMP%\avro_debug.log` (DLL), `%TEMP%\avro_config.log` (host + backend lib), `%TEMP%\avro_cs_err.log` (settings app). UTF-8 — decode via raw byte read, not console output (non-ASCII → `?`).
- **UAC from the automation shell is auto-dismissed** — `Start-Process -Verb RunAs` returns "canceled by the user" instantly; hand elevated ops (msiexec, regsvr32) to the user's admin console as pasteable one-liners, quoting GUIDs.
- **Win10 1809 floor — every new DWM/OS visual must be call-and-probe with graceful fallback**: Win11-only attrs return E_INVALIDARG on Win10 — that failure IS the shim. Never version-gate; probe and degrade; side-effectful companions only after a successful probe.

## Rules — TSF, activation & registration

- **Enablement per-user; registration per-machine.** The MSI registers machine-wide (HKLM CTF\TIP via regsvr32); the enabled-input list is per-user. Reinstall/new accounts start without it — `input_list.rs` self-heals via `input.dll!InstallLayoutOrTip` (NOT user32; creates bn-IN entry).
- **Real enablement check = per-user language list** (`HKCU\Control Panel\International\User Profile\bn-IN\{TIP_string}` + `bn-IN` in `Languages`); CTF\TIP can lie (a SYSTEM CA leaves the enable key; Win+Space empty).
- **Verify TIP registration under `HKLM\SOFTWARE\Microsoft\CTF\TIP\{clsid}`**, NOT `...\Windows\CurrentVersion\TSF\TIP` (vacuously absent on default systems).
- **Packaged (AppContainer) hosts can't load the TIP unless the DLL path DACL grants ALL APPLICATION PACKAGES / ALL RESTRICTED APPLICATION PACKAGES** (else silent base-layout fallback). Check module list + DACL before blaming TSF registration — `icacls` grant.
- **Activation is two-level** (session default vs per-thread; typing activates per-thread) + settings load/poll → **crates/tsf/AGENTS.md** § Runtime.
- **Mode switch = config-exe system hotkey** (`hotkey.rs` + `switch.rs::toggle()`). Default **Ctrl+F12**; bare F12/Alt-family defaults forbidden; press-the-combo capture.
- **`WM_APP` 0x8000; `WM_USER` 0x400.** Derive app-range constants from the crate's `WM_APP` const; when cross-process posts go silent, compare numeric values on both sides.
- **Single-instance kernel names** (#65): host pair `Local\AvroKeyboardConfig.SingleInstance` + `ShowSettings`; app pair `Local\AvroKeyboard.Config.SingleInstance` + `ShowSettings` — disjoint, ONE consumer each (`crates/config/src/single.rs`, `config-winui/Core/SingleInstance.cs`).
- Named kernel events DIE when the last handle closes — cross-consumer protocols need a **`SettingsVersion` REG_DWORD counter** (config bumps every save; each DLL polls per keystroke), not events.
- Per-user TIP disable = `ITfInputProcessorProfiles::EnableLanguageProfile(…, FALSE)` + registry mirror; `ILOT_UNINSTALL` is a silent no-op for input processors; `windows_registry::Key::open()` is read-only — use `create()`.

## Rules — engine, data & git

All engine rules in **crates/parser/AGENTS.md** (nearest-file-wins): the `NextTEx` trap; quirks (PipeToDot, Bisharga divergence, `EnableJoNukta`, English-buffer backspace); Bengali NFC/data policy; attach-`autodict.dct` probe rule. Read before touching the parser or its data. Port test-first: expectations from the Delphi side, watch the test FAIL red — "fixing" a quirk is divergence.

- Bengali data policy (NEVER NFC, `bangla.rs` atoms, autodict binary-grep trap) and all engine rules: **crates/parser/AGENTS.md**.
- **Git writes fail while TSF hosts hold `data\Database.db3`/`data\lm` open** (see Environment facts): kill the holders, or when worktree blobs are byte-identical to committed, escape via `git commit-tree`.
- Installer/release rules live in **crates/installer/AGENTS.md**; `tools\AGENTS.md` and `.github\AGENTS.md` carry the gate/release invariants (nearest-file-wins).

## Rules — process & verification

- Do NOT add speculative features/changes without proven benefit (user directive).
- **do-not-argue:** when corrected, re-check the lowest assumption (read the helper DEFINITION first) instead of arguing.
- After a pull, review the FULL incoming diff before summarizing — a diff-stat-head summary is unverified.
- An artifact with 2+ candidate bases resolves from plan docs FIRST; still ambiguous → ASK — adjectives modify the target, never re-target it.
- Anything load-bearing must be a script exit code, not a model-evaluated "done" check; a deny-list stops edit tools, not a shell (a prompt is not a harness).
- Scripted writes: verify the artifact, not the exit code — grep the target for the new symbol after multi-file edits; `file` the artifact ("data" = injected control bytes); never rewrite UTF-8 via PowerShell text pipelines (PS 5.1 double-encodes); backticks in double-quoted strings are ESCAPES — use the Edit tool.

# Project status: implemented features

What the project implements today, including its known limits. It is a stable
feature list, not a changelog: no dates, no to-do lists. History is in git;
rules for working on the code are in [AGENTS.md](AGENTS.md).

## Typing engine (`crates/parser`)

- **Phonetic conversion matches Avro Keyboard 5.6.0.** The rule table in
  `clsEnglishToBangla.pas` is ported 1:1. Three test layers pin it: a 228-case
  golden test (`delphi_oracle.rs`) generated from the Delphi source, 61
  hand-written cases for the rules that golden test cannot reach, and
  regression tests for reph (`rr` → র্) and rri-kar (`rri` + backtick → ৃ).
- **Character mode** is ported from `clsE2BCharBased.pas`: `vk_to_char`,
  jo-nukta, and the per-key gate that decides which keys the engine claims.
- **Autocorrect** is ported from `uAutoCorrect.pas`. An autocorrect match still
  beats a dictionary candidate, as in classic Avro.
- **Language-model features**, which classic Avro does not have. SmartRank
  re-orders dictionary candidates by unigram and bigram weight (96.50% vs
  90.90% top-1 on 3,000 held-out words). Word completion offers full words for
  the prefix being typed. Next-word prediction offers the next word after a
  commit. All three are off by default. The model ships as the LM pack, fetched
  as a SHA-256-pinned zip and bundled in the MSI.
- **Deliberate differences from classic Avro**, each pinned by a test:
  - A fresh install starts in dictionary mode (DICT); classic's default is
    character mode (CHAR).
  - Bisharga: `:` alone types an ASCII colon, while `` :` `` and capital `H`
    type ঃ.
  - Candidate lists carry Avro 5.7's trailing raw-English row, one row more
    than 5.6.0 shows.
  - An app shortcut (a Ctrl/Alt/Win combination) pressed mid-word commits the
    word first, then reaches the app.

## Text service (`crates/tsf`)

- **Composition.** The word being typed is held in a TSF composition
  (`ITfComposition`), so the app shows it as provisional text until it is
  committed. Losing focus commits the word rather than dropping it.
- **Candidate window.** Candidates can be selected by keyboard: cycle, page,
  or pick by number. A manual pick is remembered and offered again for the
  same romanization (`SaveCandidate`). The window follows the caret (this can
  be turned off), matches the Windows light, dark or high-contrast theme and
  re-themes when high contrast is toggled, and re-anchors when the app reflows
  the text (`ITfTextLayoutSink`). It is exposed to UI Automation with Value and
  Dock patterns and an automation id.
- **Interfaces a host can call.** `ITfFnGetLinguisticAlternates` serves the
  live candidate list. `ITfFnReconversion` reopens the last committed word as
  a candidate list; it works on that one word only, and the text is re-read
  before anything is replaced. `ITfFnSearchCandidateProvider` gives Start-menu
  search candidates from the same dictionary. `ITfFnConfigure` makes the host's
  Options menu open the settings app.
- **Where it stays out of the way.** Composition is suppressed in password
  fields (the `IS_PASSWORD` input scope) and in hosts that report TSF secure
  mode. An unreadable scope fails open, so typing is never blocked. If the host
  disables keyboard input mid-word (the `KEYBOARD_DISABLED` compartment), the
  word is committed rather than lost.
- **Mode indicator.** A floating "অ ⇄ EN" pill is shown on Bangla profiles and
  re-themes with high contrast.

## Tray host (`crates/host`)

- A tray icon that shows অ while Bangla is active and A otherwise, with a
  tooltip naming the active keyboard.
- **Switching between Avro and the previous keyboard**: left-click the icon,
  pick **Toggle Avro** from the menu, or press the system-wide hotkey (Ctrl+F12
  by default, rebindable in Settings).
- **Middle-click** the icon to open Settings.
- **Right-click menu**: Toggle Avro, Settings, Check for updates, Touch
  keyboard, About, Exit. Exit asks for confirmation before the keyboard stops
  and the tray icon disappears.
- **First run**: a one-time balloon explains that left-clicking the icon
  switches between Bangla and English.
- **Keeping the badge in step with the active keyboard.** The text service
  announces each of its own activations to the host. The host also wakes on
  foreground-window changes and on TSF activation and language-profile
  notifications, and on session events (unlock, console or remote reconnect,
  logon) it re-publishes the window handle the text service posts to.
- **Touch keyboard.** The menu item shows or hides the Windows touch keyboard
  (TabTip), and the touch-keyboard layout preference is applied when switching
  from English to Bangla.
- **Update check.** Roughly once a day (24 hours plus up to 2 hours of jitter,
  with backoff after failures) it asks GitHub for the newest stable release and
  shows a tray notification whose Details action opens the release page. The
  endpoint never returns a prerelease, so an installed prerelease is first
  offered the first stable release of its base. When that release carries the
  setup bundle and its `.sha256` sidecar, the tray also offers **Install
  update**: the bundle is downloaded, its SHA-256 is verified through the same
  read-only handle the installer is launched from, its embedded signature is
  rejected only when verification fails, and the bundle runs elevated. The host
  exits when the install succeeds; a failed or cancelled install keeps it
  running and says why.
- The installer calls the same executable for per-user setup:
  `AvroKeyboardHost.exe --enable-tip` adds the keyboard to the installing
  user's language list, and `--disable-tip` removes it at uninstall.

## Settings (`crates/config`, `crates/config-winui`)

- A WinUI 3 app, compiled to a native executable (NativeAOT). It covers typing
  options and presets, theme, user-dictionary import and export, the toggle
  hotkey, and About with an update check.
- **Runtime self-repair.** A custom entry point replaces the XAML-generated
  `Main` and turns off the Windows App SDK's install prompt, so a missing
  runtime gets a Win32 TaskDialog instead (WinUI cannot start yet): Install
  now, Copy link or Close, with the pinned installer URL always visible and
  copyable for offline users. Install now downloads the pinned installer,
  verifies its SHA-256 through the same open file it executes, runs it
  silently with elevation, and relaunches the app. The pin is
  `data/runtime-installers.pin`, shared with the setup bundle, and a test
  fails if the in-app copy drifts.
- **Health card** on the home page: a one-line summary of the install layers,
  run at launch and on demand, with a Doctor button for the details.
- **Doctor page** (nav): the single owner of check rows and repairs - install
  layers (registration, input list, dictionaries), duplicate entries for the
  other locale, host process, the session's active input profile (TSF
  `GetActiveProfile`), and a running legacy Avro engine. Rows with a known
  repair carry the action (for repairs that need elevation it copies the
  exact command to the clipboard; one repair re-adds the keyboard to the
  user's language list via `input.dll!InstallLayoutOrTip`). A **Bangla typing
  self-test** opens a scratch Notepad, selects the Bangla TIP, types real
  keys and asserts the output is Bengali - the only check that can prove
  composition, replacing the old title-and-pray. Copy report for support.
- Settings are stored under `HKCU\Software\OmicronLab\AvroKeyboard` and the
  user dictionary in `%APPDATA%\AvroKeyboard\user.dict`. Every save bumps the
  `SettingsVersion` value, which the text service polls on each keystroke, so
  changes take effect without a restart.

## Installer and release (`crates/installer`, `.github/workflows`)

- **Per-machine MSI**, built with WiX 6.0.2. It contains the text service, the
  tray host, the settings app, the engine data with the LM pack, and the
  Kalpurush and Siyam Rupali fonts. Installation registers the text service
  under HKLM with `regsvr32`, checks that the registration really landed, and
  adds the keyboard to the installing user's language list.
- **Typing needs no extra runtime.** The C runtime is linked statically into
  the text service and the tray host (`+crt-static`), so they load on a PC
  without the Visual C++ redistributable. The settings app does need the
  Windows App SDK 1.8 runtime, which the bare MSI does not install.
- **Uninstall** takes the keyboard out of the uninstalling user's language
  list, so no dead entry is left in Win+Space. A Bangla language that has other
  keyboards keeps them.
- **Setup bundle**, built by `build-setup.ps1` and attached to every tag
  release by the release workflow:
  `AvroKeyboardSetup-<version>.exe` is a WiX Burn bootstrapper that installs
  the Windows App SDK runtime and then the MSI. It is the recommended
  download. On a PC that lacks the runtime, the settings app installed by the
  bare MSI also offers Install now, which downloads the same pinned installer,
  verifies it and installs it silently. A clean Windows Sandbox machine
  confirmed the full setup path: install, settings window, tray, uninstall.
- **Code signing: not yet.** The binaries are unsigned, so SmartScreen warns
  on first download. SignPath is a dead end: the Foundation OSS application was
  declined in December 2026 (lack of public visibility) and the project is not
  re-applying. Azure Artifact Signing was ruled out too (not available to this
  org). The remaining paid option is a Certum OSS certificate (~EUR 49); the
  decided path is to stay unsigned for now and revisit only if a publisher
  identity becomes a blocker (#68). The policy that will govern signed releases
  is CODE_SIGNING_POLICY.md.
- **Release workflow** (`release.yml`), triggered by a `v*` tag. It runs the
  tests, builds the MSI for x64 and ARM64, and on the x64 runner performs a
  silent install and uninstall, asserting the registration, installed files,
  font registration and version stamps. It then writes a SHA-256 sidecar,
  attaches a SLSA build-provenance attestation on a tag build from a public
  repository (best effort; GitHub refuses attestations on a private
  repository such as this one, so there the run posts a warning instead),
  and creates a draft release with the x64 MSI attached. Publishing is a
  manual step.
- **ARM64** is built by `build-msi.ps1 -Arch arm64` and `build-setup.ps1 -Arch
  arm64`, cross-compiled on x64, and install-tested by the release pipeline
  itself on a GitHub-hosted ARM64 Windows runner: the same silent
  install/uninstall round-trip the x64 build gets, with the installed
  binaries' architecture asserted after install. When that leg passes, the
  arm64 MSI is attached to the release; typing in a native ARM64 app has
  not been tested by a human.
- **Local release draft**: `tools\release.ps1` builds the MSI, checksums it and
  creates a draft GitHub release through `gh`.

## Not included

Planned or tried at some point, then dropped for good.

- Fixed built-in keyboard layouts.
- Bijoy (non-Unicode) output.
- Settings windows built on egui or GPUI. The WinUI app is the only settings
  UI.
- The tray "typing on/off" toggle (Passthrough mode). English is typed by
  switching to another keyboard.

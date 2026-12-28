## Changes since v0.0.1-alpha.9

**Breaking changes**
- (#34) renegotiated handshake
- (#37) config schema v2

**Features**
- (#41) next-word prediction

**Fixes**
- (#38) stabilize the mode toggle
- (#40) autocorrect overwrites the exact row

**Other changes**
- (#39) release checklist for alpha.10
- (#35) caf? experiment ? more wip

**Full diff:** https://github.com/example/fixture/compare/v0.0.1-alpha.9...v0.0.1-alpha.10

Avro Keyboard for Windows (Bangla phonetic IME) - Windows installer.

**Install:** run the MSI (per-machine, needs admin). Windows 10 1809+ / Windows 11.
Select "Avro Phonetic" in Win+Space, or press Ctrl+F12 to toggle. Close any other
Avro/keyboard-translator app first.

**Contents:** TSF text service (AvroKeyboard.dll), always-on tray host,
Bangla word database + autocorrect dictionary, the LM pack (word completion,
next-word prediction and SmartRank are OFF by default; enable them in
Settings), and Kalpurush (OFL)
+ Siyam Rupali (GPL-3.0) fonts.

**Known limitations in this build:**
- The binaries are NOT yet code-signed - SmartScreen shows "Windows protected
  your PC" on first download. Verify the checksum below.
- The WinUI settings app IS included in this MSI (NativeAOT, so it needs no
  .NET runtime), but it needs the Windows App SDK runtime, which this MSI
  does not install. On a machine without that runtime the settings app will
  not start (typing is unaffected). The setup bundle that the release job builds and attaches to each release chains the sha256-pinned Windows App SDK 1.8 runtime, so use the bundle on a machine without that runtime.

Licenses: MPL-2.0 (code), SIL OFL 1.1 (Kalpurush), GPL-3.0 (Siyam Rupali),
CC-BY-4.0 (LM-pack counts derived from hishab/titulm-bangla-corpus, with
modifications - see data\lm\ATTRIBUTION.txt after install).

SHA256 (AvroKeyboard-0.0.1-alpha.10.msi): a1b2c3d4e5f6a7b8a1b2c3d4e5f6a7b8a1b2c3d4e5f6a7b8a1b2c3d4e5f6a7b8

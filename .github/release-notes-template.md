Avro Keyboard for Windows (Bangla phonetic IME) - Windows installer.

**Installer:** `AvroKeyboardSetup-{{VERSION}}.exe` (recommended - installs the Windows App SDK runtime if missing, required by the settings app) or `AvroKeyboard-{{VERSION}}.msi` (advanced/IT; the settings app needs the runtime to be present).

{{RC_NOTICE}}
**Install:** run `AvroKeyboardSetup-{{VERSION}}.exe` (recommended) or the MSI directly (per-machine, needs admin). Windows 10 1809+ / Windows 11.
Select "Avro Phonetic" in Win+Space, or press Ctrl+F12 to toggle. Close any other
Avro/keyboard-translator app first.

**Contents:** TSF text service (AvroKeyboard.dll), always-on tray host,
Bangla word database + autocorrect dictionary, the LM pack (word completion,
next-word prediction and SmartRank are OFF by default; enable them in
Settings), and Kalpurush (OFL) + Siyam Rupali (GPL-3.0) fonts.

**Known limitations in this build:**
- The binaries are NOT yet code-signed - SmartScreen shows "Windows protected
  your PC" on first download. Verify the checksum below.
- The settings app needs the Windows App SDK runtime. The recommended
  `AvroKeyboardSetup-{{VERSION}}.exe` installs it automatically if missing;
  with the bare MSI, the settings window will not open on a PC without it.
  Typing works either way.

**Privacy:** debug logging is OFF by default - nothing is written to any log
unless DebugLogging=YES is set. Every log is capped (~1 MB) and carries zero
typed content (enforced by CI) - see the README section "Logging & privacy".

Official builds come only from this repo's v* tags. Verify the download with
the companion .sha256 file (sha256sum -c, or PowerShell Get-FileHash).

Licenses: MPL-2.0 (code), SIL OFL 1.1 (Kalpurush), GPL-3.0 (Siyam Rupali),
CC-BY-4.0 (LM-pack counts derived from hishab/titulm-bangla-corpus, with
modifications - see data\lm\ATTRIBUTION.txt after install).

SHA256: {{SHA256}}

# Avro Keyboard for Windows

A Windows port of [Avro Keyboard](https://github.com/omicronlab/Avro-Keyboard),
the Bengali phonetic input method.

It runs as a native Windows text service (TSF), the kind of component Windows
uses for its own input methods, and is built on a Rust port of Avro's phonetic
engine. A tray icon and a settings app come with it.

## Features

- **Typing matches classic Avro 5.6.0, with deliberate differences.** The rule
  table, character mode and autocorrect are ported from the original Delphi
  source, and a golden test generated from that source checks the port. The
  differences (a dictionary-mode default, the language-model features and a few
  others) are listed in [PROJECT-STATUS.md](PROJECT-STATUS.md).
- **Suggestions while you type.** Candidates appear in a window beside the
  caret that matches the Windows light, dark or high-contrast theme.
  SmartRank re-orders them using an on-device n-gram language model
  (word-frequency and context statistics - no neural network, no network
  access). The same model powers word completion and next-word prediction.
  All three are off by default and can be turned on in Settings.
- **It keeps out of password fields**, where it does not compose.
- **Settings app** for typing options, presets, theme (the settings window
  only), the user dictionary and the toggle hotkey.
- **Kalpurush and Siyam Rupali fonts** are installed with the keyboard.

## Install

Requires Windows 10 1809 or later, 64-bit.

1. If classic Avro Keyboard or another keyboard translator is running, close
   it first. It translates keystrokes on its own and will interfere with this
   one.
2. Download `AvroKeyboardSetup-<version>.exe` from
   [Releases](https://github.com/potasiyam/avro-for-windows/releases) and run
   it: it installs the MSI preceded by the Windows App SDK runtime the
   Settings window needs (see below). If that runtime is already installed,
   or you need the arm64 build, run `AvroKeyboard-<version>.msi` instead. The
   install is per-machine (one UAC prompt) and adds the **অভ্র** keyboard to
   your language list during setup, so it is in Win+Space as soon as setup
   finishes.

The MSI does not install the Windows App SDK 1.8 runtime, which the Settings
window needs. Typing works without it, but on a PC that lacks the runtime the
Settings window will not open. Releases also publish
`AvroKeyboardSetup-<version>.exe` (when built), the same MSI preceded by that
runtime's installer.

## Using it

- **Switch keyboards** with Win+Space, the `Ctrl+F12` hotkey or a left-click
  on the tray icon. The hotkey toggles between Avro and your previous
  keyboard.
- **Right-click the tray icon** for Toggle Avro, Settings, Check for updates,
  Touch keyboard, About and Exit.
- The tray icon shows অ while Avro is active and A otherwise.

The hotkey only works if no other program has claimed the combination. If the
toggle does nothing, pick a different hotkey in Settings.

## Logging & privacy

Logs never contain what you type. No typed text, search query, composition or
candidate text is written to any log, and a CI check (`tools/log-gate.ps1`)
fails on any log statement that would.

The text service, the tray host and the settings app write nothing unless
debug logging is on. To turn it on, set `DebugLogging` to `YES` (a string
value) under `HKCU\Software\OmicronLab\AvroKeyboard`, then restart the tray
host and reopen the apps you type in. A fatal error in the settings app is
still shown to you in a dialog with logging off.

The files, all in `%TEMP%`:

- `avro_debug.log`: the text service. Every app hosting it appends here, with
  a `[host:pid]` prefix on each line.
- `avro_config.log`: the tray host and the settings backend.
- `avro_cs_err.log`: the settings app, only with debug logging on. Crash
  details and keyboard-switch results only.

All three are UTF-8 and start over once they pass about 1 MB, so there is no
archived history.

## Building from source

You need:

- Rust 1.97.1, pinned in `rust-toolchain.toml` and installed by `rustup`
- the .NET 10 SDK
- the Windows SDK (`rc.exe`), which comes with Visual Studio's "Desktop
  development with C++" workload
- WiX Toolset 6.0.2 with the matching UI, Util and BootstrapperApplications extensions:

```powershell
rustup toolchain install 1.97.1
dotnet tool install --global wix --version 6.0.2
wix extension add -g WixToolset.UI.wixext/6.0.2
wix extension add -g WixToolset.Util.wixext/6.0.2
wix extension add -g WixToolset.BootstrapperApplications.wixext/6.0.2
```

From the repo root, `tools\build-all.ps1` checks for the prerequisites and
stops with install instructions for anything missing, then builds the text
service, the tray host, the settings app and the MSI:

```powershell
tools\build-all.ps1
```

The individual steps, for when you only need one of them:

```powershell
cargo build --release    # AvroKeyboard.dll (text service) + AvroKeyboardHost.exe (tray host)
tools\build-winui.ps1    # the settings app
tools\build-msi.ps1      # AvroKeyboard-0.0.1-alpha.4.msi; fetches the LM pack if data\lm is missing
tools\build-setup.ps1    # AvroKeyboardSetup-<version>.exe: the MSI preceded by the Windows App SDK runtime installer
tools\test-all.ps1       # unit tests: parser, settings backend, text service, settings-app core
tools\quality-gates.ps1  # rustfmt, clippy, the tests, and checks on README claims and doc links
```

`build-all.ps1` does not run the tests.

The settings app can run straight from its build output
(`crates\config-winui\bin\Debug\net10.0-windows10.0.19041.0\win-x64\AvroKeyboardConfig.exe`),
and the tray menu's Settings item starts it from there. The MSI ships it
compiled to a native executable (NativeAOT), so end users do not need .NET.

[AGENTS.md](AGENTS.md) has the repository layout and the debugging notes.

## Status

Pre-release. The typing engine, candidate window, tray host, settings app and
installer are implemented; [PROJECT-STATUS.md](PROJECT-STATUS.md) lists what
exists and what was left out. Work is tracked on the
[dev board](https://github.com/users/potasiyam/projects/1).

## License

The code is MPL-2.0. It is a port of Avro Keyboard, which is also MPL-2.0;
see [LICENSE.md](LICENSE.md). Bundled files keep their own licenses:

- Siyam Rupali font: GPL-3.0, without the font exception
- Kalpurush font: SIL OFL 1.1
- Language-model counts derived from `hishab/titulm-bangla-corpus`: CC-BY-4.0,
  attribution only

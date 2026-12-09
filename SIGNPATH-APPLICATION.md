# SignPath Foundation application packet

Fill the form at https://signpath.org/apply with the values below.
Prerequisite: the repository must be **public** (SignPath verifies build origin from public source).

## Form values

| Field | Value |
|---|---|
| Project name | Avro Keyboard for Windows |
| Repository | https://github.com/potasiyam/avro-for-windows |
| Homepage / download page | https://github.com/potasiyam/avro-for-windows/releases |
| License | MPL-2.0 |
| Code signing policy | https://github.com/potasiyam/avro-for-windows/blob/main/CODE_SIGNING_POLICY.md |
| Build system | GitHub Actions (`.github/workflows/release.yml`), GitHub-hosted Windows runners, automated build from tagged commits |
| What is signed | `AvroKeyboard-<version>.msi` (WiX MSI installer) and the PE files inside it (TSF IME DLL, tray host, settings app) |
| Project description | Avro Keyboard is a free Bangla (Bengali) phonetic input method editor for Windows 10/11, implemented as a Text Services Framework (TSF) text service. It lets users type Bangla using romanized phonetic input in any Windows application, with an always-on tray host, a Bangla word database and autocorrect dictionary, and a WinUI settings app. It is an independent MPL-2.0 reimplementation of the classic Avro Keyboard (OmicronLab), distributed as a signed MSI from GitHub Releases. |

## Description (longer version, if the form allows)

Avro Keyboard for Windows is a Bangla phonetic IME built on the Windows Text
Services Framework (TSF). Users type Bangla phonetically (e.g. "ami" -> আমি)
in any application that supports TSF, including WinUI, WPF, Win32 and UWP hosts.
The project ships:

- a TSF text service DLL (`AvroKeyboard.dll`)
- an always-on tray host that provides the toggle hotkey and daily update check
- a Bangla word database and autocorrect dictionary
- a WinUI settings application
- a per-machine WiX MSI installer

The project is a fresh, independent implementation licensed under MPL-2.0,
inspired by the long-standing Avro Keyboard by OmicronLab. The phonetic engine
port derives from Avro's MPL-2.0 state machine, which is why the whole project
uses MPL-2.0.

## After acceptance (checklist)

1. Create SignPath organization; enable MFA.
2. Add Trusted Build System "GitHub.com" to the organization; link to the project.
3. Create project `avro-keyboard-windows`, artifact configuration for the MSI zip.
4. Create signing policy `release` with manual approval by the approver role.
5. Install the SignPath GitHub App on the repository.
6. Add `SIGNPATH_API_TOKEN`, `SIGNPATH_ORGANIZATION_ID`, `SIGNPATH_PROJECT_SLUG`,
   `SIGNPATH_POLICY_SLUG` as GitHub secrets/variables.
7. In `release.yml`: upload unsigned MSI as artifact -> `signpath/github-action-submit-signing-request`
   -> download signed MSI -> checksum -> publish.

## Artifact configuration sketch (verify against docs.signpath.io)

```xml
<artifact-configuration xmlns="http://signpath.io/artifact-configuration">
  <zip-file>
    <msi-file path="AvroKeyboard-0.0.1-alpha.2.msi">
      <pe-file path="AvroKeyboard.dll" />
      <pe-file path="AvroKeyboardApp.exe" />
      <pe-file path="AvroKeyboardTray.exe" />
      <msi-sign />
    </msi-file>
  </zip-file>
</artifact-configuration>
```

Exact element names must be checked against https://docs.signpath.io/artifact-configuration
when the project is accepted; the structure is: sign inner PE files first, then the MSI.

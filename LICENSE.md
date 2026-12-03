# License

## Our code

**Avro Keyboard** is developed by **OmicronLab**.

All original code in this repository (the Rust crates, TSF shell, config GUI,
installer scripts, and documentation authored by us) is licensed under the
**Mozilla Public License 2.0** (MPL-2.0).

This project is a fresh, independent implementation of Bangla phonetically
(``Avro Phonetic``) typing. It is written in Rust and derives the phonetic
engine algorithm from the Avro-Keyboard project
(<https://github.com/mugli/Avro-Keyboard>, MPL-2.0). Because the phonetic
engine port is a derivative of Avro's MPL-2.0 state machine, the whole project
uses MPL-2.0 so that those derivative files remain under a compatible license.

Full text of MPL-2.0: <https://www.mozilla.org/MPL/2.0/>

Source files state their origin and license in their leading doc comments
(the parser files cite the Delphi unit each was ported from); per-file
MPL-2.0 header blocks are not enforced. For files where an explicit header
is preferred, the canonical form is:

```
Copyright (c) 2026 OmicronLab

This Source Code Form is subject to the terms of the Mozilla Public
License, v. 2.0. If a copy of the MPL was not distributed with this
file, You can obtain one at https://mozilla.org/MPL/2.0/.
```

## Bundled third-party data and assets

This project is not just our code — it redistributes data and fonts from the
Avro-Keyboard project. Each item retains its own license. None of these
license terms impose any obligation on our original code beyond what MPL-2.0
already permits; they only govern the bundled files themselves.

### Avro data (MPL-2.0)

The following files are taken verbatim from Avro-Keyboard (MPL-2.0,
<https://github.com/mugli/Avro-Keyboard>) and remain MPL-2.0:

- `data/autodict.dct` — phonetic auto-correct dictionary
- `data/Database.db3` — SQLite word database (~150k words, 45 per-phoneme tables + Suffix table)

These files are data, not executable code. They are redistributed under
MPL-2.0 with their original copyright notices intact.

### Language-model n-gram data (MPL-2.0 vocabulary + CC-BY-4.0 counts)

The installer bundles the LM pack — `data/lm/{unigram,succ,bigram}.fst`
plus `manifest.txt` — the word-frequency and word-pair counts behind word
completion, next-word prediction, and SmartRank:

- **Vocabulary**: the words of `data/Database.db3` — MPL-2.0 (above).
- **Counts**: derived from the
  [hishab/titulm-bangla-corpus](https://huggingface.co/datasets/hishab/titulm-bangla-corpus)
  dataset (Hishab), licensed **CC-BY-4.0**
  (<https://creativecommons.org/licenses/by/4.0/>), **with modifications**
  (aggregated word-frequency and word-pair counts, pruned and
  canonicalized; distributed as binary FST blobs).

The CC-BY-4.0 attribution travels beside the blobs as `data/lm/ATTRIBUTION.txt`
in every installed copy. The corpus itself is not distributed.

### Fonts

The MVP installer bundles two Bangla fonts, taken from Avro-Keyboard's
`assets/fonts/` directory (Unicode variants only):

- **Kalpurush** — SIL Open Font License (OFL-1.1). Source:
  <https://github.com/potasiyam/Kalpurush>. Redistributable with the OFL
  license text; the installer must ship `OFL.txt` alongside the font.
- **Siyam Rupali** — GNU GPL **v3** (as shipped upstream, **no GPL font exception**).
  Source: <https://github.com/potasiyam/Siyam-Rupali>. Redistributable with the
  GPL text; the installer must ship the license text alongside the font.
  Corresponding source: the repository carries the TTF plus the VTT hinting
  program source (`1.064.vtp`, verified 2026-11-05); outline sources
  (`.sfd`/`.glyphs`-class) are not separately published — the source offer
  for this font points at that repository.

Font licenses do not apply to the software and do not affect the licensing of
our code.

## Brand assets (artwork)

All artwork in this repository is **OmicronLab's own work** — there is no
third-party art and nothing to clear (authorship confirmed by the maintainer,
2026-11-06, issue #64):

- `assets/*.svg`, `avro.ico`, `avro-installer.ico`, `avro-amber-512.png`,
  `avro-ink-512.png`, `avro-tray-*.rgba`, `avro-512.png`,
  `assets/avro-titlebar-48.png`

The icons ship in the MSI (the `avro-installer.ico` product icon, `avro.ico`
on the settings app and host exes, the tray icon in the host), so they are
distributed files and need a declared license.
**License declaration pending maintainer decision** (issue #64): the options
on record are (A) MPL-2.0 — same terms as the code, (B) CC-BY-4.0, or
(C) all-rights-reserved. No choice has been recorded yet; all three are
compatible with the MSI shipping as-is because the artwork is ours. This
paragraph must be replaced with the actual declaration once the maintainer
records the choice.

## Reference projects consulted (no code copied)

- **Microsoft SampleIME** — TSF sample (MIT). Structural reference for the
  TSF shell interfaces.
- **saschanaz/ime-rs** (MIT), **chewing/windows-chewing-tsf** (GPL), **imekit**
  — feasibility references for Rust TSF development.
- **OpenBangla/rupantor-rs** (MPL-2.0) — evaluated and **rejected** as a
  dependency; the parser is ported fresh to keep full control of the engine.

## License compatibility summary

| Component                       | Origin                | License in this project |
|---------------------------------|-----------------------|-------------------------|
| Our Rust source                 | Written fresh         | MPL-2.0                 |
| phonetic engine (port)          | Derivative of Avro    | MPL-2.0                 |
| autodict.dct                    | Avro-Keyboard         | MPL-2.0                 |
| Database.db3                    | Avro-Keyboard         | MPL-2.0                 |
| Kalpurush (Unicode TTF)         | potasiyam/Kalpurush   | OFL-1.1                 |
| Siyam Rupali (Unicode TTF)      | Siyam Rupali authors  | GPL v3 (no font exception) |
| LM pack vocabulary              | Avro-Keyboard (DB)    | MPL-2.0                 |
| LM pack counts                  | hishab/titulm-bangla-corpus | CC-BY-4.0 (with modifications) |
| Brand artwork (icons/svg)       | OmicronLab (own work) | declaration pending (A/B/C — see Brand assets) |

No GPL code is copied (the GPL font is bundled data with its own license). This project is MPL-2.0 + independent font and data licenses (CC-BY-4.0 for the LM counts, attribution-only — see the compatibility research record in `data/README.md`).

## Notices shipped with this copy

An installed copy carries the full picture alongside the binaries:
`THIRD-PARTY-NOTICES.md` (dependency licenses + the bundled-data section),
the font license texts in `data/fonts/`, and `data/lm/ATTRIBUTION.txt` (the
CC-BY-4.0 credit for the corpus-derived counts). The notices file is
regenerated from `Cargo.toml` by `tools/make-notices.ps1` (cargo-about) and
CI fails if the committed copy drifts from the regenerated output.

**The WinUI settings app is NOT yet distributed** (it is not packaged into
the MSI — the installer ships the host + TIP + data + fonts only). Its
NuGet dependencies are already documented in
`crates/config-winui/THIRD-PARTY-NOTICES.md`: `Microsoft.WindowsAppSDK`
1.8 (the binary package ships under Microsoft Software License Terms — NOT
MIT; its source repo is MIT — and the package sets
`requireLicenseAcceptance=true`, so its `license.txt` must be presented when
packaging lands) and `CommunityToolkit.WinUI.Controls.SettingsControls` 8.2
(MIT, .NET Foundation). That file must ship beside `AvroKeyboardConfig.exe`
in the packaging pass.

# AGENTS.md — crates/parser (phonetic engine)

Nearest-file-wins context for the pure phonetic engine. Project-wide
rules: root AGENTS.md.

## Delphi fidelity doctrine

- **Oracle blind spot.** The 228-case `delphi_oracle.rs` golden test expands
  bare `Cnv` calls ONLY — rules guarded by lookarounds
  (`PrevT`/`NextT`/`NextTEx`/`Begining`/`Vowel`/`Consonent`) can break
  silently without failing it (the `next_t_ex` off-by-one killed all reph
  `rr`→র্ and `rri\``→ৃ generation). Prefer targeted regression tests for
  guarded paths (reph, rri-kar, vowel-backtick, hasanta-then-vowel); rule
  edits are last resort.
- **`NextTEx` parameter order + off-by-one trap.** Delphi declares
  `NextTEx(iLength, skipstart)` (length FIRST, skip SECOND) and computes
  `MidStr(pEnglishText, pos + skipstart + 1, iLength)` with **1-based**
  `pos`; in Rust's 0-based `self.pos` the start index is
  `self.pos + skipstart + 1` (the trailing `+1` is the 1-based→0-based
  adjustment, NOT optional). Either mistake silently disables every guarded
  rule using it, oracle-blind. `PrevT`/`PrevTEx`/`NextT`
  have no such trap.
- **Port test-first** (user directive): expectations from the Delphi side
  (procedure AND the helper definitions it calls), never from our Rust
  output; watch the test FAIL (red) before porting — a new test that
  passes first run tests nothing. Pin the quirks (the faithful bugs ARE
  the spec: CutText's leading-vs-trailing `:` asymmetry, AddSuffix's
  un-revalidated stems, the autocorrect-beats-dictionary selection row).
- "Tests pass" ≠ faithful: state coverage gaps explicitly — never assert
  1:1 from a partial suite.
- **When corrected, re-check your foundations — do not argue.** A hand-trace
  is only as good as the helper semantics assumed: before tracing any rule
  calling `PrevT`/`NextT`/`NextTEx`/`Begining`/etc., read that helper's
  DEFINITION first (parameter order AND the 1-based index math). Re-examine
  the lowest assumption when contradicted (the `Read` that found the
  `korrmo` bug was cheaper than the argument).
- **Any LM-blob-dependent test must carry its own loud-skip guard**
  (`require_real_lm!` in `word_completion.rs`): the LM pack is build-time
  fetched for MSI builds only; CI runners never see it, so a test authored
  with the dev machine's pack attached fails DB-only on CI.

## Deliberate quirks — never "fix" them

- **`PipeToDot` types a PERIOD, not a dāri.** Avro default
  `PipeToDot='YES'` routes the `|` key as `.` through `Dot()`'s
  `Cnv('.`', '.')`: `translate('|')` -> `"."`.
- **Bisharga mapping is a deliberate divergence (user directive):** bare
  `:` types a literal ASCII colon; `:`+backtick and capital `H` produce ঃ
  (B_BISHARGA). Classic was the reverse and lowercased `H` in
  `CorrectCase`; `H` is the only preserve-list addition in `correct_case`,
  verified safe (0 of the 249 Cnv patterns and 0 autodict keys contain
  `H`; re-verified 2026-11-04). Pinned in `guarded_branches_match_delphi`
  — never "fix" it back.
- **Avro default `EnableJoNukta='NO'`.** Shift+J gives জ (not জ়) by
  default; `EngineOptions::enable_jo_nukta`/`PhoneticParser` default
  `false` to match; `compose()` syncs the flag at runtime.
- **Backspace edits the ENGLISH buffer, never Bangla chars.** Backspace
  pops one English char; on a single-`a` buffer it deletes the আ entirely
  (classic `DoBackspace`'s `Length(EnglishT)-1 <= 0` branch: engine reset,
  key passes through). There is NO "আ degrades to অ" behavior (pinned by
  `single_char_backspace_deletes_never_degrades_to_orthographic_vowel`);
  `a` = আ — **অ is a different keystroke, word-initial `o`** (smallO rule).
- Candidate lists carry 5.7's raw-English trailing row (upstream
  `eca1761`) — one more than installed 5.6.0; selection semantics
  identical (pinned by the 18-word `classic_pipeline_battery` vs
  `tests/fixtures/classic_report_56_57.txt`).

## Bengali data policy

- **NEVER apply NFC** (user directive): ড়/ঢ়/য় are Unicode
  composition-EXCLUDED, so NFC DECOMPOSES the classic data form — 21% of
  Database.db3 is deliberately precomposed and would be mangled beyond what
  the precomposed-built regexes can match — composition-exclusion is the
  whole policy, there is nothing deeper to consult).
- `bangla.rs` is the single source of atoms, 1:1 with BanglaChars.pas —
  never introduce a char literal when a constant exists; expected Bangla
  strings in tests are BUILT from constants, never typed (typing produced
  decomposed ভাই+য়+ের, কাড+় — three separate test bugs).
- **The canonicalization IS the Bengali closure**
  (`bangla.rs::canonicalize_bengali`, user directive: precomposed
  preferred, search form-immune): compose exactly the five decomposable
  pairs (ড+়→ড়, ঢ+়→ঢ়, য+়→য়, ে+া→ো, ে+ৗ→ৌ) at bucket-cache and suffix
  load — nothing broader.
- `C:\ProgramData\Avro Keyboard\autodict.dct` is a binary-grep trap: its
  legacy-encoded symbol rows make grep classify it binary and SILENTLY
  SKIP matches — grep the bundled `data/autodict.dct`, never the runtime
  copy.

## Diagnostic engines mirror the shipped config

Any probe/harness claiming "dict mode" must attach the bundled
`data/autodict.dct` (`with_autocorrect(Autocorrect::load(...))`): a bare
`Engine::new()` + `attach_db` runs with an EMPTY autocorrect dict and
measures a configuration we never ship (pinned by
`sonar_autocorrect_form_beats_dict_like_classic`). A "dict vs LM" table is
only meaningful after it (the sonar incident).

# AGENTS.md — crates/tsf (TSF text service)

Nearest-file-wins context for the inproc COM DLL (`service.rs`,
`edit_session.rs`, `log.rs`, …). Project-wide rules: root `AGENTS.md`.
Registration/installer/mode-switch rules stay in the root file (they span
installer + config + host).

## COM & session invariants

- **Composition model**: the word lives in an
  `ITfComposition`; sessions rewrite `composition.GetRange()` with plain
  `SetText(ec, 0, …)` per key; commit = text in range + `EndComposition`
  (ownership-drop BEFORE the call — our own end fires
  `OnCompositionTerminated` synchronously). Supersedes commit-and-rewrite
  (`SetText(TF_ST_CORRECTION)` per keystroke — CUAS hosts fed it to the app
  as literal input, consoles inserted verbatim).
- `SessionAction::{Char, Backspace, Commit, Select*}`; the engine advances
  inside `DoEditSession` (only when the session actually runs). **NEVER
  `TF_ES_ASYNCDONTCARE`** (inline callback re-enters the host
  mid-keystroke): `TF_ES_SYNC` first; if the callback did NOT run (sync lock
  refused via outer OR inner HRESULT — intermittent from key callbacks),
  retry exactly once with `TF_ES_ASYNC`.
- **Approved deviation (input-scope read):** sync-lock refusal fails open
  with NO `TF_ES_ASYNC` retry — a late read belongs to the next keystroke.
- **Key handling is weasel-shaped**: `process_key` runs FULLY in
  `OnTestKeyDown` (Illustrator/CUAS only delivers non-eaten keys there —
  `OnKeyDown` never fires for them) with a `test_key_down_pending` dedup
  flag so hosts that deliver both don't double-process. Non-eaten key while
  composing → `Commit` BEFORE the key reaches the app (correct word/space
  ordering everywhere).
- **Never hand-roll TSF vtable calls** — `StartComposition`/`GetRange`/
  `EndComposition` are all bound in windows 0.62 (the old `com_ext.rs` "gap"
  called the wrong method entirely — deleted). Before bypassing the
  bindings, find a working implementation of the SAME call (chewing-tsf is
  the pure-Rust TSF reference). If a host crashes in TSF modules right after
  a TIP log line, check Application event log Event 1000 for the faulting
  module before touching code (the COM-vtables lesson).
- **Panic-safety (0xc0000409 lesson):** code reachable from COM callbacks
  never unwraps and never holds a `RefCell` borrow across a TSF COM call
  that could re-enter (`EndComposition` fires the sink synchronously).
- Focus loss (`OnSetFocus(FALSE)` / `OnKillThreadFocus`) commits the word
  (Avro keeps the typed text; never lose the word on alt-tab).
- Bare modifier keydowns (Shift/Ctrl/Alt/Win/Caps/Num/Scroll) must NOT end
  the current word (`is_modifier_vk`) — this fixed `jI→জঈ`, `sTar→সটার`.
- `vk_to_char` assumes a **US QWERTY base layout**; the engine claims the
  WHOLE digit row (`0x30..=0x39 => true`) so the base layout never types
  those keys. Letters use logical shift, digits/OEM raw shift (CapsLock
  flips letters — as in Avro — but NOT the digit row); `vk_to_char` mirrors
  `clsE2BCharBased.MyProcessVKeyDown` formula-for-formula.
- The Microsoft inbox Bengali IME uses composition/Latin-preedit; inline
  shaped Indic composition is avoided by design. `TF_DISPLAYATTRIBUTE`
  cannot affect shaping (color/underline only).

## Debugging

- **Wrong-output debug order** (the 4-attempt lesson): when the DLL log and
  the screen contradict, check (1) running IME/translator processes +
  installed programs, (2) installed/active keyboard layouts, (3) only then
  our own code; the durable fix is usually making the TIP claim the keys
  itself (eat + commit) — the 4-attempt lesson.
- A fresh host process (kill/reopen Notepad) is required to pick up a
  rebuilt DLL.

## Runtime: activation & settings

- **Activation is TWO-LEVEL: session default vs per-thread.** TYPING through a
  TIP activates it on the focused app's THREAD; a later session-default switch
  does NOT deactivate it there. Fix (both layers): `WM_INPUTLANGCHANGEREQUEST`
  posted to the foreground window on switch-out
  (`switch.rs::post_language_change`) + the fail-open gate in `eat_key`
  (`tsf/active.rs`). Diagnosis: CONFIG log = session state only; DLL log
  (`eaten=` lines) = what the user actually types.
- Settings: read by `tsf/settings.rs` on `TextService::new` + `Activate()`
  from `HKCU\Software\OmicronLab\AvroKeyboard`, with `uRegistrySettings.pas`
  defaults baked in (own key, NOT classic's — absent → Avro defaults); GUI
  persists same hive + `user.dict`, bumps `SettingsVersion`; DLL polls per
  keystroke. `Passthrough` typing-off flag REMOVED — Ctrl+F12 switch-out is
  the English path.
- **Badge announce**: the TIP posts `WM_APP_BADGE` (0x8002, `wParam` 3=activate
  / 4=deactivate, `lParam` = packed pid+tid) to the host-published `BadgeHwnd`
  (REG_QWORD in the settings hive). Fail-open: a stale HWND fails the
  `IsWindow` probe and the announce is dropped with one log line — typing is
  never affected.

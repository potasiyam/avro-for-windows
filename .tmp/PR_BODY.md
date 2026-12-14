## Summary

Two host fixes in `crates/host/src/main.rs`.

### 1. `#64` - remaining modal info boxes shown under the Host borrow

Follow-up to #63/#48. The consent prompt already used the decide-under-borrow / ask-outside seam (`consent_flow`); the remaining modal `MessageBoxW` sites still ran with a live `with_host` borrow, so every re-entrant handler (tray clicks, hotkeys, WM_TIMER ticks) was refused for the life of the box.

- New pure seam `info_flow(decide, show)` next to `consent_flow` (for boxes that carry no answer back).
- `Host::info_box` / `Host::show_about` became free functions `info_box(owner, ..)` / `about_box(owner)` so they cannot be called while the borrow is held by construction.
- `check_updates` / `check_and_reschedule` now RETURN the manual result text instead of showing the box; the caller shows it after the borrow drops.
- Restructured: `WM_APP_UPDATE_INSTALL_FAILED`, `WM_APP_UPDATE_CHECK`, `MENU_CHECK_UPDATES`, `MENU_ABOUT`.
- Red-first tests `install_failure_box_runs_outside_the_host_borrow` and `manual_check_result_box_runs_outside_the_host_borrow` assert `HOST_BORROWED` is clear while the box runs.

### 2. `hide_balloon` clears the first-run hint arm

Post-merge note from the #66/#67 review: `show_balloon` clears `first_run_armed` when it replaces the balloon, but `hide_balloon` retired the balloon without clearing it - a later click/timeout could latch a hint that is no longer on screen. One line + a test pinning the post-hide latch contract.

## Gates

- `cargo fmt --all -- --check` - clean
- `cargo test -p avro-keyboard-host` - 87 passed, 0 failed
- `cargo clippy -p avro-keyboard-host --all-targets -- -D warnings` - clean
- `tools/log-gate.ps1` - PASS (53 files, 240 strings, 0 violations)

## Docs

No user-facing feature change, so `PROJECT-STATUS.md` is untouched.

//! Named-kernel-object guards for the host and the WinUI config app
//! (#65). TWO disjoint pairs — the `Local\AvroKeyboardConfig.*` pair is
//! held and consumed ONLY by the host process (the "Config" in those
//! names is a historical misnomer: `acquire` is called from the host's
//! `main`, never from either config exe), while the
//! `Local\AvroKeyboard.Config.*` pair is held and consumed ONLY by the
//! WinUI config app (`crates/config-winui`): the host probes its mutex
//! and signals its event, but never holds either. Each event follows the
//! named-kernel-object holder rule — the consumer holds the handle or the
//! signal dies with the object; each event therefore has exactly ONE
//! consumer, so a manual-reset event's reset can never swallow another
//! consumer's observation.

#![allow(unsafe_code)]

use std::sync::OnceLock;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, WAIT_OBJECT_0,
};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, OpenMutexW, ResetEvent, SetEvent, WaitForSingleObject,
    SYNCHRONIZATION_SYNCHRONIZE,
};

/// HOST's single-instance mutex (second host launch loses, signals the
/// show event below, exits). Name says "Config"; owner is the host —
/// kept unchanged so installed hosts and this one never coexist.
pub const MUTEX_NAME: &str = "Local\\AvroKeyboardConfig.SingleInstance";
/// Event a second HOST launch signals to ask the running host to reveal
/// the settings window. Held + awaited + reset by the host only.
pub const SHOW_EVENT_NAME: &str = "Local\\AvroKeyboardConfig.ShowSettings";

/// WinUI config app's single-instance mutex (AvroKeyboardConfig.exe holds
/// it for its lifetime; `config_app_running` probes it). Distinct namespace
/// from the host pair above — the host holds the `AvroKeyboardConfig.*`
/// mutex itself, so the app reusing that name would see the HOST and exit
/// at every launch (#65).
pub const CONFIG_MUTEX_NAME: &str = "Local\\AvroKeyboard.Config.SingleInstance";
/// Event the WinUI config app holds; the host (and the app's own second
/// instance) signal it to restore/focus the existing settings window
/// instead of spawning a duplicate (#65). Held + consumed by the app only.
pub const CONFIG_SHOW_EVENT_NAME: &str = "Local\\AvroKeyboard.Config.ShowSettings";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

// SAFETY: OpenMutexW/CreateMutexW with a NUL-terminated wide name owned for the call; handle semantics only, no pointer aliasing.
/// Does a named mutex exist right now (i.e. is its holder process alive)?
fn mutex_exists(name: &str) -> bool {
    let name = wide(name);
    unsafe {
        match OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, PCWSTR(name.as_ptr())) {
            // The probe handle must NOT outlive the check: windows-rs HANDLE
            // has no Drop, so a leaked handle would keep the mutex object
            // alive after its owner dies — every later probe would then see
            // a phantom "running" app and the spawn fallback would never
            // fire again (caught live in #65 verification).
            Ok(h) => {
                let _ = CloseHandle(h);
                true
            }
            Err(_) => false,
        }
    }
}

fn acquire_named(name: &str) -> bool {
    // Fast probe: an existing mutex means another instance won.
    if mutex_exists(name) {
        return false;
    }
    let name = wide(name);
    unsafe {
        // Held for the process lifetime; the kernel drops it at exit.
        // CreateMutexW also *opens* an existing name and windows-rs reports
        // both outcomes as `Ok` — disambiguate with ERROR_ALREADY_EXISTS.
        let Ok(_h) = CreateMutexW(None, false, PCWSTR(name.as_ptr())) else {
            return true; // fail open
        };
        GetLastError().0 != ERROR_ALREADY_EXISTS.0
    }
}

/// Try to become the only instance; `false` = another instance is running
/// (caller should reveal its window and exit). Idempotent within a process;
/// unexpected API failures fail OPEN — a broken guard degenerates to
/// multi-instance behavior, better than refusing to start.
pub fn acquire() -> bool {
    static FIRST: OnceLock<bool> = OnceLock::new();
    *FIRST.get_or_init(|| acquire_named(MUTEX_NAME))
}

/// Create-and-open a manual-reset event by NAME (the holder rule's
/// primitive: the signal survives only while the caller keeps the handle
/// alive). Split out of [`held_show_event`] so the accessor test can run
/// on per-run names without touching the production events (#57 review).
fn held_event_named(name: &str) -> Option<HANDLE> {
    let name = wide(name);
    // SAFETY: CreateEventW with a NUL-terminated wide name owned for the call; the handle is returned to the caller, no pointer aliasing.
    unsafe { CreateEventW(None, true, false, PCWSTR(name.as_ptr())).ok() }
}

/// The first instance's held handle to the show event (created on first
/// use, never closed — one handle per process, reclaimed at exit).
pub fn held_show_event() -> Option<HANDLE> {
    static HELD: OnceLock<isize> = OnceLock::new();
    let raw = *HELD.get_or_init(|| {
        held_event_named(SHOW_EVENT_NAME)
            .map(|h| h.0 as isize)
            .unwrap_or(0)
    });
    (raw != 0).then_some(HANDLE(raw as *mut _))
}

/// Create-and-hold the show event (first instance, once per process).
/// The held handle is what keeps a second instance's signal alive.
pub fn hold_show_event() {
    let _ = held_show_event();
}

/// Signal the running instance to show its settings window (second
/// instance, best-effort). Only durable because that instance called
/// [`hold_show_event`]; otherwise this create→set→close destroys the
/// signaled state with the object.
pub fn signal_show() {
    signal_named(SHOW_EVENT_NAME);
}

/// Is the WinUI config app running (holding its single-instance mutex)?
/// The host asks this before spawning a settings process (#65): if the
/// app holds the mutex, the host signals [`CONFIG_SHOW_EVENT_NAME`] and
/// the existing window reveals itself — no duplicate.
pub fn config_app_running() -> bool {
    mutex_exists(CONFIG_MUTEX_NAME)
}

/// Signal the running WinUI config app to restore/focus its window
/// (host→app reveal path, #65; also used by the app's own second
/// instance). Durable only while that app holds its show event — which it
/// does for its whole lifetime; with no app running the create→set→close
/// destroys the signaled state with the object (a quiet no-op).
pub fn signal_config_show() {
    signal_named(CONFIG_SHOW_EVENT_NAME);
}

/// Set a named manual-reset event, best-effort. The object stays alive
/// only if a consumer currently holds a handle to it (holder rule).
fn signal_named(name: &str) {
    let name = wide(name);
    // SAFETY: create→set→close with a NUL-terminated wide name owned for
    // the call; the handle never outlives this block, no pointer aliasing.
    unsafe {
        if let Ok(event) = CreateEventW(None, true, false, PCWSTR(name.as_ptr())) {
            let _ = SetEvent(event);
            let _ = CloseHandle(event);
        }
    }
}

/// Non-consuming peek at the held show event (first instance).
pub fn show_signaled() -> bool {
    held_show_event().map(peek_signaled).unwrap_or(false)
}

/// Non-consuming peek at a manual-reset event handle.
fn peek_signaled(h: HANDLE) -> bool {
    // SAFETY: WaitForSingleObject(0) on a kernel handle owned by the caller; no pointer aliasing.
    unsafe { WaitForSingleObject(h, 0) == WAIT_OBJECT_0 }
}

/// Consume the show signal (first instance, after acting on it).
pub fn reset_show_event() {
    if let Some(h) = held_show_event() {
        // SAFETY: ResetEvent on the process-lifetime handle held by hold_show_event (holder rule).
        unsafe {
            let _ = ResetEvent(h);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_acquire_with_same_name_loses() {
        // Hermetic: unique per-run name, so a real running config exe can
        // never flake this test.
        let name = format!("Local\\AvroKeyboardConfig.Test.{}", std::process::id());
        assert!(acquire_named(&name), "first acquire must win");
        assert!(!acquire_named(&name), "second acquire must see the mutex");
    }

    #[test]
    fn show_signal_survives_signaler_close() {
        // Holder rule, hermetically: a first instance holds the event, a
        // second instance signals and exits (closing its handle), and the
        // holder must still observe the signal. Per-run name, so a real
        // tray host can neither flake the unsignaled asserts nor have its
        // pending show request swallowed by our reset (WO5.11).
        let name = format!(
            "Local\\AvroKeyboardConfig.TestSurvive.{}",
            std::process::id()
        );
        let held = held_event_named(&name).expect("fixture event");
        assert!(!peek_signaled(held), "fresh event must be unsignaled");
        signal_named(&name);
        assert!(
            peek_signaled(held),
            "signal must survive the signaler's close"
        );
        unsafe {
            let _ = ResetEvent(held);
        }
        assert!(!peek_signaled(held), "reset must clear the signal");
        unsafe {
            let _ = CloseHandle(held);
        }
    }

    #[test]
    fn config_app_probe_sees_held_mutex_and_nothing_else() {
        // Hermetic: unique per-run names, so a real running config app can
        // never flake this test.
        let held = format!("Local\\AvroKeyboardConfig.TestProbe.{}", std::process::id());
        assert!(acquire_named(&held), "fixture mutex must be acquired");
        assert!(mutex_exists(&held), "probe must see the held mutex");
        assert!(
            !mutex_exists(&format!(
                "Local\\AvroKeyboardConfig.TestProbe.absent.{}",
                std::process::id()
            )),
            "probe of an unheld name must report not-running"
        );
    }

    #[test]
    fn config_show_signal_reaches_the_holder() {
        // Host→app reveal path (#65): the app holds its show event for its
        // lifetime, the host's signal_named must land on it, and the host's
        // own event must stay untouched until it is the target — the two
        // pairs are disjoint by name. Hermetic: both fixture events use
        // per-run names, so neither a real tray host nor a parallel test
        // can flake this check by touching the production events (issue
        // #57). Goes through the production primitives
        // (`held_event_named`/`peek_signaled`, which
        // `held_show_event`/`show_signaled` wrap with the constant names).
        assert_ne!(
            SHOW_EVENT_NAME, CONFIG_SHOW_EVENT_NAME,
            "the host and app event pairs must stay disjoint by name"
        );
        let app_name = format!(
            "Local\\AvroKeyboardConfig.TestShowApp.{}",
            std::process::id()
        );
        let host_name = format!(
            "Local\\AvroKeyboardConfig.TestShowHost.{}",
            std::process::id()
        );
        let app = held_event_named(&app_name).expect("fixture event");
        let host = held_event_named(&host_name).expect("fixture event");
        signal_named(&app_name);
        assert!(peek_signaled(app), "signal_named must set the held event");
        assert!(
            !peek_signaled(host),
            "signal_named must target by name, not signal every event"
        );
        // And the other direction, so the pair check above is not just the
        // namespace keeping two unrelated events apart (#58 review): the
        // same primitive must be able to set the host event when asked.
        signal_named(&host_name);
        assert!(
            peek_signaled(host),
            "signal_named must also reach the host event by name"
        );
        unsafe {
            let _ = ResetEvent(app);
            let _ = ResetEvent(host);
            let _ = CloseHandle(app);
            let _ = CloseHandle(host);
        }
    }
}

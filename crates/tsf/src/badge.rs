//! Badge announcement: the TIP posts its own Activate/Deactivate (pid +
//! Win32 thread id) to the host's published hwnd — no host-side API can
//! observe another thread's TIP. Contract twin: `crates/config/src/badge.rs`.
//!
//! Fail-open (#183): the announce is best-effort by design. A published hwnd
//! that fails the `IsWindow` probe is stale/dead; the announce is dropped
//! with exactly one log line per announce — typing is never affected and
//! there is no retry. The host re-publishes its hwnd (startup, every badge
//! wake, WTS session events), so a stale entry self-heals without any
//! DLL-side state.

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{IsWindow, PostMessageW};
use windows_registry::CURRENT_USER;

const KEY_BADGE_HWND: &str = "BadgeHwnd";
/// WM_APP is 0x8000 in Win32 (0x400 is WM_USER) — mirrors the host.
const WM_APP_BADGE: u32 = 0x8000 + 2;
/// WPARAM source tags: 3 = activated, 4 = deactivated.
const WAKE_ACTIVATE: usize = 3;
const WAKE_DEACTIVATE: usize = 4;

/// Outcome of one announce attempt — how `wake_host` failed open (or
/// posted). Logged callers and unit tests pin the contract; nothing here
/// ever retries (the host re-publishes its hwnd).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WakeOutcome {
    /// Delivered to a live published window.
    Posted,
    /// No hwnd published (host not started, or killed without Exit).
    NoPublishedHwnd,
    /// Published hwnd failed the `IsWindow` probe — announce dropped.
    StalePublishedHwnd,
    /// `PostMessageW` rejected the post — announce dropped.
    PostFailed,
}

/// Our TIP activated on `tid` (the hosting app's Win32 thread id).
pub(crate) fn tip_activated(tid: u32) {
    crate::alog!("badge: announced activate tid={tid}");
    wake_host(WAKE_ACTIVATE, tid);
}

/// Our TIP deactivated on `tid`.
pub(crate) fn tip_deactivated(tid: u32) {
    crate::alog!("badge: announced deactivate tid={tid}");
    wake_host(WAKE_DEACTIVATE, tid);
}

fn wake_host(src: usize, tid: u32) -> WakeOutcome {
    let hwnd = CURRENT_USER
        .open(crate::settings::APP_KEY)
        .ok()
        .and_then(|k| k.get_u64(KEY_BADGE_HWND).ok())
        .unwrap_or(0);
    if hwnd == 0 {
        // Designed no-host state (the DLL can load before the host starts,
        // or after a host killed without Exit): silent no-op.
        return WakeOutcome::NoPublishedHwnd;
    }
    // The published value can outlive its window (host killed without Exit,
    // hwnd reuse): the IsWindow probe is the fail-open gate — drop this
    // announce instead of posting into a stale/reused hwnd (#183).
    // SAFETY: Win32 call with local in/out buffers and handles owned by this window/object; failures checked or explicitly ignored by design.
    if !unsafe { IsWindow(Some(HWND(hwnd as *mut _))) }.as_bool() {
        crate::alog!("badge: published hwnd=0x{hwnd:X} not alive — announce dropped");
        return WakeOutcome::StalePublishedHwnd;
    }
    let packed = ((std::process::id() as u64) << 32) | tid as u64;
    // SAFETY: Win32 call with local in/out buffers and handles owned by this window/object; failures checked or explicitly ignored by design.
    unsafe {
        if let Err(e) = PostMessageW(
            Some(HWND(hwnd as *mut _)),
            WM_APP_BADGE,
            WPARAM(src),
            LPARAM(packed as isize),
        ) {
            crate::alog!("badge: PostMessageW failed for hwnd=0x{hwnd:X}: {e}");
            return WakeOutcome::PostFailed;
        }
    }
    WakeOutcome::Posted
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::LRESULT;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, PeekMessageW, RegisterClassW, HWND_MESSAGE,
        MSG, PM_REMOVE, WINDOW_EX_STYLE, WNDCLASSW, WS_OVERLAPPED,
    };

    /// windows-rs `DefWindowProcW` is a Rust-ABI wrapper (not `extern
    /// "system"`), so it cannot serve as a `WNDPROC` directly — same reason
    /// candidate_window.rs declares its own proc.
    // SAFETY: OS wndproc shim: forwards every message to DefWindowProcW with the arguments the OS passed in.
    unsafe extern "system" fn test_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }

    /// The four tests below mutate the REAL HKCU `BadgeHwnd` value (a live
    /// host may even be reading it) — cargo runs tests on parallel threads,
    /// so every registry-mutating test holds this lock for its whole body.
    static REG_LOCK: Mutex<()> = Mutex::new(());

    /// Restores the snapshot on drop — panic-safe, so a failing assert
    /// inside a test body can never leave a fabricated hwnd in the real
    /// HKCU value a live host might read.
    struct BadgeHwndRestore(Option<u64>);

    impl Drop for BadgeHwndRestore {
        fn drop(&mut self) {
            if let Ok(key) = CURRENT_USER.create(crate::settings::APP_KEY) {
                match self.0 {
                    Some(v) => {
                        let _ = key.set_u64(KEY_BADGE_HWND, v);
                    }
                    None => {
                        let _ = key.remove_value(KEY_BADGE_HWND);
                    }
                }
            }
        }
    }

    /// Snapshot `BadgeHwnd`, set `value`, run `f`, restore the snapshot —
    /// via a drop guard, so the restore runs even if `f` panics on an
    /// assert. Net-zero like `crates/config/src/badge.rs`'s round-trip test
    /// — the test must not unpublish a live host's badge path.
    fn with_badge_hwnd<T>(value: Option<u64>, f: impl FnOnce() -> T) -> T {
        let _guard = REG_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let before = CURRENT_USER
            .open(crate::settings::APP_KEY)
            .ok()
            .and_then(|k| k.get_u64(KEY_BADGE_HWND).ok());
        let _restore = BadgeHwndRestore(before);
        if let Ok(key) = CURRENT_USER.create(crate::settings::APP_KEY) {
            match value {
                Some(v) => {
                    let _ = key.set_u64(KEY_BADGE_HWND, v);
                }
                None => {
                    let _ = key.remove_value(KEY_BADGE_HWND);
                }
            }
        }
        f()
    }

    /// Message-only window with `DefWindowProcW` (idiom from
    /// candidate_window.rs) — receives posted WM_APP-range messages without
    /// ever being shown or enumerated. Unique class per call: tests run in
    /// parallel on one thread's window-manager session.
    fn create_test_message_window(class: &str) -> HWND {
        let class_name: Vec<u16> = class.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: pointerless module-handle query for this test image; nothing to violate.
        let hinstance = unsafe { GetModuleHandleW(None) }.unwrap_or_default().into();
        let wc = WNDCLASSW {
            lpfnWndProc: Some(test_wnd_proc),
            hInstance: hinstance,
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        // SAFETY: one-shot class registration with a local buffer that outlives the call; failures asserted.
        let atom = unsafe { RegisterClassW(&wc) };
        assert_ne!(atom, 0, "RegisterClassW failed for {class}");
        // SAFETY: window creation on the current thread from the class registered above; parameters are locals; failure asserted.
        unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(class_name.as_ptr()),
                None,
                WS_OVERLAPPED, // never shown
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE), // message-only parent
                None,
                Some(hinstance),
                None,
            )
            .expect("CreateWindowExW failed for the badge test window")
        }
    }

    /// Drain `hwnd`'s queue until `message` arrives (PM_REMOVE) — fail loud
    /// on a bounded wait instead of hanging the test run forever.
    fn pump_until(hwnd: HWND, message: u32) -> MSG {
        let mut msg = MSG::default();
        for _ in 0..10_000 {
            // SAFETY: Win32 call with local in/out buffers and handles owned by this window/object; failures checked or explicitly ignored by design.
            let found = unsafe { PeekMessageW(&mut msg, Some(hwnd), 0, 0, PM_REMOVE) };
            if found.as_bool() && msg.message == message {
                return msg;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        panic!("badge wake {message:#06x} never arrived on the test window's queue");
    }

    /// Wire contract: WM_APP is 0x8000 (0x400 is WM_USER) — a drifted
    /// constant would fail silently as zero deliveries (§badge-announce).
    #[test]
    fn wire_constants_are_pinned() {
        assert_eq!(WM_APP_BADGE, 0x8002);
        assert_eq!(WAKE_ACTIVATE, 3);
        assert_eq!(WAKE_DEACTIVATE, 4);
    }

    #[test]
    fn absent_published_hwnd_is_a_silent_noop() {
        with_badge_hwnd(None, || {
            assert_eq!(wake_host(WAKE_ACTIVATE, 42), WakeOutcome::NoPublishedHwnd);
        });
    }

    #[test]
    fn stale_published_hwnd_is_detected_without_panicking() {
        // 1 is never a live window handle; the IsWindow probe must classify
        // it as stale and drop the announce instead of posting into it.
        with_badge_hwnd(Some(1), || {
            assert_eq!(
                wake_host(WAKE_ACTIVATE, 42),
                WakeOutcome::StalePublishedHwnd
            );
        });
    }

    #[test]
    fn live_message_window_receives_packed_announce() {
        let hwnd = create_test_message_window("AvroBadgeWakeActivateTest");
        with_badge_hwnd(Some(hwnd.0 as usize as u64), || {
            assert_eq!(wake_host(WAKE_ACTIVATE, 0x42), WakeOutcome::Posted);
        });
        let msg = pump_until(hwnd, WM_APP_BADGE);
        assert_eq!(msg.message, WM_APP_BADGE, "the badge wake message");
        assert_eq!(msg.wParam.0, WAKE_ACTIVATE, "wparam carries the src tag");
        let packed = msg.lParam.0 as usize;
        assert_eq!(
            packed >> 32,
            std::process::id() as usize,
            "high dword = pid"
        );
        assert_eq!(packed & 0xFFFF_FFFF, 0x42, "low dword = tid");
        // SAFETY: our own test window, created above; failure explicitly ignored (test teardown).
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
    }

    #[test]
    fn live_message_window_receives_deactivate_tag() {
        let hwnd = create_test_message_window("AvroBadgeWakeDeactivateTest");
        with_badge_hwnd(Some(hwnd.0 as usize as u64), || {
            assert_eq!(wake_host(WAKE_DEACTIVATE, 0x42), WakeOutcome::Posted);
        });
        let msg = pump_until(hwnd, WM_APP_BADGE);
        assert_eq!(msg.message, WM_APP_BADGE, "the badge wake message");
        assert_eq!(msg.wParam.0, WAKE_DEACTIVATE, "wparam carries the src tag");
        let packed = msg.lParam.0 as usize;
        assert_eq!(
            packed >> 32,
            std::process::id() as usize,
            "high dword = pid"
        );
        assert_eq!(packed & 0xFFFF_FFFF, 0x42, "low dword = tid");
        // SAFETY: our own test window, created above; failure explicitly ignored (test teardown).
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
    }
}

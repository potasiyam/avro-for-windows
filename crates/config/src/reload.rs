//! Cross-process "settings changed" signal: a `SettingsVersion` REG_DWORD
//! counter in the settings hive — config bumps after every save, each loaded
//! DLL polls per keystroke and reloads on change. Multi-consumer by
//! construction (named kernel events die with the last handle; this counter
//! does not).

#![allow(unsafe_code)]

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Threading::{CreateEventW, SetEvent};
use windows_registry::{Type, CURRENT_USER};

use crate::persist::APP_KEY;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Value name of the settings version counter (REG_DWORD).
pub const SETTINGS_VERSION_VALUE: &str = "SettingsVersion";

/// Read the current settings version (0 when absent/unreadable).
pub fn settings_version() -> u32 {
    let Ok(key) = CURRENT_USER.open(APP_KEY) else {
        return 0;
    };
    key.get_u32(SETTINGS_VERSION_VALUE).unwrap_or(0)
}

/// Announce that settings changed: increment `SettingsVersion`. Every loaded
/// DLL reloads on its next keystroke. Returns the new version.
pub fn bump_settings_version() -> u32 {
    let Ok(key) = CURRENT_USER.create(APP_KEY) else {
        return settings_version();
    };
    let next = settings_version().wrapping_add(1);
    let written = key.set_u32(SETTINGS_VERSION_VALUE, next);
    // Wake the always-on host so it re-registers the hotkey without polling:
    // exactly ONE waiter (the host holds its handle for the process lifetime
    // — holder rule), so the multi-consumer event trap does not apply. The
    // DLL keeps using the counter.
    signal_host();
    match written {
        Ok(()) => next,
        Err(_) => settings_version(),
    }
}

/// Named event the settings UIs signal and the host waits on — exactly ONE
/// waiter (the host). The multi-consumer channel for DLLs is the counter.
pub const HOST_SIGNAL_EVENT: &str = "Local\\AvroKeyboard.Host.SettingsChanged";

/// Producer side: create → set → close (safe even when no host is running —
/// a missing host just means the event object vanishes again).
pub fn signal_host() -> bool {
    let name = wide(HOST_SIGNAL_EVENT);
    // SAFETY: kernel handle owned locally (or name-based creation that is fail-open by design); no pointer aliasing across the boundary.
    unsafe {
        let Ok(h) = CreateEventW(None, false, false, PCWSTR(name.as_ptr())) else {
            return false;
        };
        let ok = SetEvent(h).is_ok();
        let _ = CloseHandle(h);
        ok
    }
}

/// Consumer side (host): open (or create) and return the handle — the caller
/// holds it for the process lifetime and waits on it. Auto-reset: each
/// signal wakes exactly one wait.
pub fn open_host_signal() -> Option<HANDLE> {
    let name = wide(HOST_SIGNAL_EVENT);
    // SAFETY: kernel handle owned locally (or name-based creation that is fail-open by design); no pointer aliasing across the boundary.
    unsafe { CreateEventW(None, false, false, PCWSTR(name.as_ptr())).ok() }
}

/// True when the counter mechanism is healthy (value readable as DWORD).
/// Used by tests and diagnostics only.
#[allow(dead_code)]
fn version_readable() -> bool {
    match CURRENT_USER.open(APP_KEY) {
        Ok(key) => key
            .get_type(SETTINGS_VERSION_VALUE)
            .map(|t| t == Type::U32)
            .unwrap_or(false),
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Both tests below mutate the same live `SettingsVersion` counter and
    /// restore it; cargo runs tests in parallel threads, so they must not
    /// interleave their read-bump-assert-restore sequences.
    static HIVE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn hive_guard() -> std::sync::MutexGuard<'static, ()> {
        HIVE_LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Restores the live counter on drop, so a failing assert cannot leave
    /// the shared hive dirty for whatever test runs next.
    struct VersionRestore(u32);

    impl Drop for VersionRestore {
        fn drop(&mut self) {
            if let Ok(key) = CURRENT_USER.create(APP_KEY) {
                let _ = key.set_u32(SETTINGS_VERSION_VALUE, self.0);
            }
        }
    }

    #[test]
    fn bump_increments_and_is_readable() {
        let _guard = hive_guard();
        // Touches the real hive (the same value production reads); the guard
        // restores the original value afterwards. Restoring to a 0 that was
        // previously absent is equivalent: the DLL compares last-seen vs
        // current, and 0 == absent.
        let before = settings_version();
        let _restore = VersionRestore(before);
        let bumped = bump_settings_version();
        assert_eq!(bumped, before.wrapping_add(1));
        assert_eq!(settings_version(), bumped);
        assert!(version_readable());
    }

    /// #96 regression: the host re-registers the hotkey only on this signal,
    /// so saving the combo must bump the version. Re-saves the CURRENT pair
    /// (values unchanged) and the guard restores the counter.
    #[test]
    fn mode_switch_save_bumps_version() {
        let _guard = hive_guard();
        let (vk, mods) = crate::persist::load_mode_switch_key();
        let before = settings_version();
        let _restore = VersionRestore(before);
        assert!(crate::persist::save_mode_switch_key(&vk, &mods).is_ok());
        assert_eq!(settings_version(), before.wrapping_add(1));
    }
}

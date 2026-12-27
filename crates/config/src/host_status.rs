//! Host build-version publish contract for the settings About page.
//!
//! A version is read-only status, so it rides the SAME shared registry key
//! the host already publishes status into for the TIP badge and the update
//! checker ([`crate::badge`]) instead of a new IPC protocol. The host holds
//! `Local\AvroKeyboardConfig.SingleInstance` (see [`crate::single`]) for its
//! whole lifetime, so the settings app trusts a published value only while
//! that mutex exists and otherwise shows the PE FileVersion string (PE
//! fallback normally full; suffix only for legacy base-only PE) (a host
//! killed without Exit leaves a stale REG_SZ behind).

use windows_registry::CURRENT_USER;

/// REG_SZ under `persist::APP_KEY`. C# twin:
/// `AvroKeyboardConfig.Core.HostStatus.KeyHostVersion`.
pub const KEY_HOST_VERSION: &str = "HostVersion";

/// Full build version. release.yml sets `AVRO_FULL_VERSION` to the tag's
/// full version (`X.Y.Z[-label.N]`) while the workspace version is stamped
/// to base for MSI ProductVersion + PE numeric fields (PE strings carry
/// full via build.rs); without that variable (local builds) the workspace
/// version is already the full pre-release version.
pub const FULL_VERSION: &str = match option_env!("AVRO_FULL_VERSION") {
    // An empty/whitespace variable (a compose/CI default) must not publish
    // a blank About row - treat it like an unset one (same filter as the
    // host build.rs). `str::trim` is not const, hence the byte check.
    Some(v) if non_blank(v) => v,
    _ => env!("CARGO_PKG_VERSION"),
};

/// Is there at least one non-whitespace byte? `const` twin of
/// `!v.trim().is_empty()` for the const initializer above.
const fn non_blank(v: &str) -> bool {
    let bytes = v.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b' ' | b'\t' | b'\n' | b'\r' => {}
            _ => return true,
        }
        i += 1;
    }
    false
}

/// Publish the running host's full version for the settings About page.
/// Called wherever the host re-publishes its badge hwnd (startup, settings
/// reload, badge wake, session re-attach), so a settings reset that wipes
/// the subtree heals on the next event instead of lying until restart.
pub fn publish_host_version() {
    if let Ok(key) = CURRENT_USER.create(crate::persist::APP_KEY) {
        let _ = key.set_string(KEY_HOST_VERSION, FULL_VERSION);
    }
}

/// Remove the published version on a clean host exit; the liveness gate in
/// the settings app covers a host that was killed instead.
pub fn unpublish_host_version() {
    if let Ok(key) = CURRENT_USER.create(crate::persist::APP_KEY) {
        let _ = key.remove_value(KEY_HOST_VERSION);
    }
}

/// REG_SZ under `persist::APP_KEY`: the host's mode-switch hotkey registration
/// outcome for one settings version — "{vk}|{mods}|{ok}|{settings_version}"
/// (decimal; ok is 1/0). Published on every `load_combo` (startup + settings
/// reload) so the settings app can verify a just-saved combo actually
/// registered (issue #115). C# twin: `Core/HostStatus.KeyModeSwitchHotkeyStatus`.
pub const KEY_MODE_SWITCH_HOTKEY_STATUS: &str = "ModeSwitchHotkeyStatus";

/// Encode one registration status (see [`KEY_MODE_SWITCH_HOTKEY_STATUS`]).
pub fn encode_hotkey_status(vk: u32, mods: u32, ok: bool, settings_version: u32) -> String {
    format!("{vk}|{mods}|{}|{settings_version}", u8::from(ok))
}

/// Parse a published status; strict — exactly four decimal fields, ok 0/1.
pub fn parse_hotkey_status(s: &str) -> Option<(u32, u32, bool, u32)> {
    let mut parts = s.split('|');
    let vk: u32 = parts.next()?.parse().ok()?;
    let mods: u32 = parts.next()?.parse().ok()?;
    let ok = match parts.next() {
        Some("0") => false,
        Some("1") => true,
        _ => return None,
    };
    let version: u32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((vk, mods, ok, version))
}

/// Publish the registration outcome for the combo `load_combo` just applied.
pub fn publish_hotkey_status(vk: u32, mods: u32, ok: bool, settings_version: u32) {
    if let Ok(key) = CURRENT_USER.create(crate::persist::APP_KEY) {
        let _ = key.set_string(
            KEY_MODE_SWITCH_HOTKEY_STATUS,
            &encode_hotkey_status(vk, mods, ok, settings_version),
        );
    }
}

/// Remove the published status on a clean host exit (liveness gate in the
/// settings app covers a host that was killed instead).
pub fn unpublish_hotkey_status() {
    if let Ok(key) = CURRENT_USER.create(crate::persist::APP_KEY) {
        let _ = key.remove_value(KEY_MODE_SWITCH_HOTKEY_STATUS);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_version_publish_unpublish_round_trip() {
        // Net-zero: a running host's published value is snapshotted and
        // restored so the test never hides the live About row.
        let before = CURRENT_USER
            .open(crate::persist::APP_KEY)
            .ok()
            .and_then(|k| k.get_string(KEY_HOST_VERSION).ok());
        publish_host_version();
        let written = CURRENT_USER
            .open(crate::persist::APP_KEY)
            .and_then(|k| k.get_string(KEY_HOST_VERSION))
            .expect("HostVersion REG_SZ after publish");
        assert_eq!(written, FULL_VERSION);
        unpublish_host_version();
        let absent = CURRENT_USER
            .open(crate::persist::APP_KEY)
            .map(|k| k.get_string(KEY_HOST_VERSION).is_err())
            .unwrap_or(true);
        assert!(absent, "unpublish removes the value");
        if let Some(v) = before {
            if let Ok(key) = CURRENT_USER.create(crate::persist::APP_KEY) {
                let _ = key.set_string(KEY_HOST_VERSION, &v);
            }
        }
    }

    #[test]
    fn hotkey_status_encode_parse_round_trip() {
        assert_eq!(
            parse_hotkey_status(&encode_hotkey_status(123, 2, true, 7)),
            Some((123, 2, true, 7))
        );
        assert_eq!(
            parse_hotkey_status(&encode_hotkey_status(0, 0, false, 0)),
            Some((0, 0, false, 0))
        );
    }

    #[test]
    fn hotkey_status_parse_rejects_garbage() {
        for bad in [
            "",
            "1|2|3",
            "1|2|1|3|4",
            "a|2|1|3",
            "1|2|2|3",
            "1|2|1|-3",
            " 1|2|1|3",
        ] {
            assert_eq!(parse_hotkey_status(bad), None, "rejected: {bad:?}");
        }
    }

    #[test]
    fn hotkey_status_publish_unpublish_round_trip() {
        // Net-zero: snapshot/restore like the HostVersion round-trip.
        let before = CURRENT_USER
            .open(crate::persist::APP_KEY)
            .ok()
            .and_then(|k| k.get_string(KEY_MODE_SWITCH_HOTKEY_STATUS).ok());
        publish_hotkey_status(123, 2, true, 7);
        let written = CURRENT_USER
            .open(crate::persist::APP_KEY)
            .and_then(|k| k.get_string(KEY_MODE_SWITCH_HOTKEY_STATUS))
            .expect("ModeSwitchHotkeyStatus REG_SZ after publish");
        assert_eq!(written, "123|2|1|7");
        unpublish_hotkey_status();
        let absent = CURRENT_USER
            .open(crate::persist::APP_KEY)
            .map(|k| k.get_string(KEY_MODE_SWITCH_HOTKEY_STATUS).is_err())
            .unwrap_or(true);
        assert!(absent, "unpublish removes the value");
        if let Some(v) = before {
            if let Ok(key) = CURRENT_USER.create(crate::persist::APP_KEY) {
                let _ = key.set_string(KEY_MODE_SWITCH_HOTKEY_STATUS, &v);
            }
        }
    }

    #[test]
    fn full_version_is_never_empty() {
        assert!(!FULL_VERSION.trim().is_empty());
    }
}

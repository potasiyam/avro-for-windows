//! Host-side publish contract for TIP badge announcements: the TIP DLL
//! posts its Activate/Deactivate to the hwnd published here. DLL twin:
//! `crates/tsf/src/badge.rs`; rationale: no public API reports another
//! thread's active TIP, so the DLL must announce.

use windows_registry::CURRENT_USER;

/// The host's badge-wake window (REG_QWORD under `persist::APP_KEY`).
pub const KEY_BADGE_HWND: &str = "BadgeHwnd";
/// Badge wake message — mirrors host `main.rs::WM_APP_BADGE` (WM_APP is
/// 0x8000 in Win32; WM_USER is 0x400).
pub const WM_APP_BADGE: u32 = 0x8000 + 2;
/// Update-check request from the settings About page — mirrors host
/// `main.rs::WM_APP_UPDATE_CHECK` (WM_APP + 3). The page posts this to the
/// published badge HWND; the host runs the check and writes the result state.
pub const WM_APP_UPDATE_CHECK: u32 = 0x8000 + 3;

/// Publish the hidden window that receives badge wakes.
pub fn publish_badge_hwnd(hwnd: usize) {
    if let Ok(key) = CURRENT_USER.create(crate::persist::APP_KEY) {
        let _ = key.set_u64(KEY_BADGE_HWND, hwnd as u64);
    }
}

/// Remove the published hwnd on exit; a host killed without Exit leaves
/// the value until the next start re-publishes (§badge-announce).
pub fn unpublish_badge_hwnd() {
    if let Ok(key) = CURRENT_USER.create(crate::persist::APP_KEY) {
        let _ = key.remove_value(KEY_BADGE_HWND);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn badge_hwnd_publish_unpublish_round_trip() {
        // Net-zero: a running host's published hwnd is snapshotted and
        // restored — the test must not unpublish the live badge path.
        let before = CURRENT_USER
            .open(crate::persist::APP_KEY)
            .ok()
            .and_then(|k| k.get_u64(KEY_BADGE_HWND).ok());
        publish_badge_hwnd(0x1234_5678_9ABC_DEF0);
        let written = CURRENT_USER
            .open(crate::persist::APP_KEY)
            .and_then(|k| k.get_u64(KEY_BADGE_HWND))
            .expect("BadgeHwnd REG_QWORD after publish");
        assert_eq!(written, 0x1234_5678_9ABC_DEF0);
        unpublish_badge_hwnd();
        let absent = CURRENT_USER
            .open(crate::persist::APP_KEY)
            .map(|k| k.get_u64(KEY_BADGE_HWND).is_err())
            .unwrap_or(true);
        assert!(absent, "unpublish removes the value");
        if let Some(v) = before {
            publish_badge_hwnd(v as usize);
        }
    }
}

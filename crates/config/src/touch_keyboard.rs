//! Windows touch-keyboard (TabTip) layout-preference sync — the pure
//! registry half of #188's one-directional EN→BN layout push. The host
//! (`crates/host/src/tabtip.rs`) owns the process-level side (restarting
//! TabTip); this module only reads and writes the TabletTip hive, so it
//! stays spawn-free and unit-testable.

use windows_registry::CURRENT_USER;

/// TabTip's per-user preference hive. `1.7` is the subkey modern builds
/// read; creating it on a machine without TabTip is harmless (TabTip is the
/// only reader).
pub const TABLETTIP_KEY: &str = "Software\\Microsoft\\TabletTip\\1.7";
/// TKB layout preference. Community sources disagree on the non-zero
/// encoding, so we only ever write the one value every source agrees on:
/// 0 = default layout.
pub const KEY_LAYOUT_PREFERENCE: &str = "KeyboardLayoutPreference";
/// Last-used modality: 0 = the keyboard, not handwriting.
pub const KEY_LAST_HANDWRITING: &str = "LastUsedModalityWasHandwriting";
/// The desired value for BOTH DWORDs (PREFERENCE_DEFAULT / HANDWRITING_NO).
pub const DESIRED_DWORD: u32 = 0;

/// Truth table (pure, unit-tested):
///
/// | pref     | handwriting | needs_sync |
/// |----------|-------------|------------|
/// | Some(0)  | Some(0)     | false      | steady state
/// | None     | None        | true       | never set — set once
/// | None     | Some(0)     | true       | half-set — complete it
/// | Some(0)  | None        | true       | half-set — complete it
/// | Some(n)  | _           | true       | any nonzero disagrees
/// | _        | Some(n)     | true       | any nonzero disagrees
///
/// Absent counts as needing set: a fresh machine (or one where TabTip never
/// wrote the values) gets our preference written on the first Bangla entry.
pub fn needs_sync(pref: Option<u32>, handwriting: Option<u32>) -> bool {
    pref != Some(DESIRED_DWORD) || handwriting != Some(DESIRED_DWORD)
}

/// Read the two DWORDs under `HKCU\...\TabletTip\1.7` (`None` each when the
/// key or value is absent).
fn read_current() -> (Option<u32>, Option<u32>) {
    let key = CURRENT_USER.open(TABLETTIP_KEY).ok();
    let get = |name: &str| key.as_ref().and_then(|k| k.get_u32(name).ok());
    (get(KEY_LAYOUT_PREFERENCE), get(KEY_LAST_HANDWRITING))
}

/// Push the desired layout preference, calling `restart` (the TabTip
/// restart — the host's job; this crate never spawns processes) only when a
/// value actually moved. Returns whether a write happened. One-directional
/// by design: nothing is restored on the Bangla→English leg.
pub fn sync_if_needed(restart: impl FnOnce()) -> bool {
    let (pref, handwriting) = read_current();
    if !needs_sync(pref, handwriting) {
        return false;
    }
    let Ok(key) = CURRENT_USER.create(TABLETTIP_KEY) else {
        return false;
    };
    // Both values are attempted; a partial write still restarts (TabTip
    // re-reads whatever landed) and reports true — the next Bangla entry
    // re-syncs anything left behind.
    let pref_ok = key.set_u32(KEY_LAYOUT_PREFERENCE, DESIRED_DWORD).is_ok();
    let hand_ok = key.set_u32(KEY_LAST_HANDWRITING, DESIRED_DWORD).is_ok();
    if !pref_ok && !hand_ok {
        return false; // nothing landed — no restart, retry on the next entry
    }
    restart();
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steady_state_needs_no_sync() {
        assert!(!needs_sync(Some(0), Some(0)));
    }

    #[test]
    fn absent_counts_as_needing_set() {
        // Fresh machine: TabTip never wrote the values — set them once.
        assert!(needs_sync(None, None));
        // Half-set: one value present, the other never written.
        assert!(needs_sync(None, Some(0)));
        assert!(needs_sync(Some(0), None));
    }

    #[test]
    fn any_nonzero_value_needs_sync() {
        assert!(needs_sync(Some(1), Some(0)));
        assert!(needs_sync(Some(0), Some(1)));
        assert!(needs_sync(Some(1), Some(1)));
        assert!(needs_sync(Some(2), None));
        assert!(needs_sync(None, Some(3)));
    }
}

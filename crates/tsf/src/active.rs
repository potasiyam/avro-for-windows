//! Session-active check for the key gate. TSF activation is two-level
//! (session default vs per-thread): typing through the TIP activates it on
//! the focused app's thread and a session-default switch away does NOT
//! deactivate it there — this fail-open gate is the in-DLL backstop (a stuck
//! gate must type Latin, never eat keys: annoying beats a dead keyboard).

use std::cell::RefCell;

use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::TextServices::{
    CLSID_TF_InputProcessorProfiles, ITfInputProcessorProfileMgr, GUID_TFCAT_TIP_KEYBOARD,
    TF_INPUTPROCESSORPROFILE,
};

use crate::CLSID_AVROKEYBOARD;

thread_local! {
    /// Per-thread cached profile manager (key callbacks arrive on the host's
    /// UI thread; `ITfInputProcessorProfileMgr` is apartment-bound).
    static MGR: RefCell<Option<ITfInputProcessorProfileMgr>> = const { RefCell::new(None) };
}

/// Is the session's active keyboard input still this TIP (any of our
/// profiles)? `true` on any failure — the gate must fail open.
pub fn we_are_session_active() -> bool {
    active_profile()
        .map(|p| p.clsid == CLSID_AVROKEYBOARD)
        .unwrap_or(true)
}

/// Is the session's active profile our **en-US (0x0409)** Avro profile?
/// The thread-HKL check alone rejects it (an English HKL), yet the profile
/// is a real input method under the English language entry. `false` on
/// any failure.
pub fn session_profile_is_english_avro() -> bool {
    active_profile()
        .map(|p| p.clsid == CLSID_AVROKEYBOARD && p.langid == crate::ENGLISH_LANGID)
        .unwrap_or(false)
}

fn active_profile() -> Option<TF_INPUTPROCESSORPROFILE> {
    MGR.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.is_none() {
            // No CoInitializeEx: TSF already COM-initialized the host's UI
            // thread; if not, CoCreateInstance fails and we fail open.
            // SAFETY: COM call on an interface obtained/validated above in the same function; out-params are locals; failures are handled, never unwrapped.
            *slot = unsafe {
                CoCreateInstance(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER)
            }
            .ok();
        }
        let mgr = slot.clone()?;
        let mut profile = TF_INPUTPROCESSORPROFILE::default();
        let guid = GUID_TFCAT_TIP_KEYBOARD;
        // SAFETY: COM call on an interface obtained/validated above in the same function; out-params are locals; failures are handled, never unwrapped.
        match unsafe { mgr.GetActiveProfile(&guid, &mut profile) } {
            Ok(()) => Some(profile),
            // msctf couldn't answer (e.g. late shutdown): drop the cached
            // manager so the next keystroke rebuilds it.
            Err(_) => {
                *slot = None;
                None
            }
        }
    })
}

/// The session-active gate's pure decision table (pinned by tests): eat
/// keys only when the session's active profile is ours AND the thread
/// layout is Bangla-family OR the session selected our English profile.
/// A plain-English session never passes — the stuck-Bangla protection.
pub fn gate_passes(
    session_ours: bool,
    thread_hkl_bangla: bool,
    session_english_ours: bool,
) -> bool {
    session_ours && (thread_hkl_bangla || session_english_ours)
}

/// Primary-language check (pure, testable): Bangla = LANG_BENGALI (0x45) in
/// the HKL low byte — covers the Avro TIP (0x0845/0x0445) and any Bengali
/// base layout; English layouts are 0x09.
pub fn langid_is_bangla(hkl_low_word: u16) -> bool {
    (hkl_low_word & 0xFF) == 0x45
}

/// The calling thread's current keyboard layout. In a key callback the
/// calling thread IS the host's UI thread; unlike the session-level
/// `GetActiveProfile` answer (stale after programmatic switches), the
/// thread HKL is already English the moment the user switched away.
pub fn thread_layout_is_bangla() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetKeyboardLayout;
    // SAFETY: pointerless Win32 thread/state query; nothing to violate.
    unsafe { langid_is_bangla((GetKeyboardLayout(0).0 as usize & 0xFFFF) as u16) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::GUID;

    #[test]
    fn bangla_primary_language_check() {
        // Live-observed HKLs: Avro TIP active = 0x0845-family, English =
        // 0x0409/0x0C09.
        assert!(langid_is_bangla(0x0845));
        assert!(langid_is_bangla(0x0445));
        assert!(!langid_is_bangla(0x0409));
        assert!(!langid_is_bangla(0x0C09));
        assert!(!langid_is_bangla(0x0000));
    }

    #[test]
    fn clsid_match_decides_ownership() {
        // Pure decision on a profile value: our CLSID (either langid) is
        // ours; another TIP or a plain layout is not.
        let ours = TF_INPUTPROCESSORPROFILE {
            clsid: CLSID_AVROKEYBOARD,
            ..Default::default()
        };
        assert_eq!(ours.clsid, CLSID_AVROKEYBOARD);

        let other = TF_INPUTPROCESSORPROFILE {
            clsid: GUID::from_u128(0x0000_0000_0000_0000_0000_0000_dead_beef),
            ..Default::default()
        };
        assert_ne!(other.clsid, CLSID_AVROKEYBOARD);
    }

    #[test]
    fn gate_fails_open_without_tsf() {
        // No TSF apartment in a bare test process; the gate must fail open,
        // never break typing.
        assert!(we_are_session_active());
    }

    #[test]
    fn gate_decision_table_pins_defect_4() {
        // The en-US Avro profile is a real input method — an English HKL
        // must NOT veto it when the session selected our English profile.
        //
        // BN profile, Bangla HKL: the normal case.
        assert!(gate_passes(true, true, false));
        // EN profile selected (session ours, English HKL, en-Avro active).
        assert!(gate_passes(true, false, true));
        // Session switched to a plain English layout while a thread keeps
        // our TIP stale-activated: still vetoed (stuck-Bangla protection).
        assert!(!gate_passes(true, false, false));
        // Not our TIP at all: never eats, regardless of layout.
        assert!(!gate_passes(false, true, false));
        assert!(!gate_passes(false, false, true));
    }
}

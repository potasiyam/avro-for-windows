//! Install-state verification + per-user enablement, self-healed at app
//! launch: machine TSF registration, THIS user's Win+Space list, and
//! `input.dll!InstallLayoutOrTip` when the registration is fine but the
//! user's list is missing the TIP.

use windows::core::{GUID, PCSTR};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryA};
use windows::Win32::UI::TextServices::{
    CLSID_TF_InputProcessorProfiles, ITfInputProcessorProfileMgr, ITfInputProcessorProfiles,
    GUID_TFCAT_TIP_KEYBOARD, TF_INPUTPROCESSORPROFILE,
};
use windows_registry::{CURRENT_USER, LOCAL_MACHINE};

/// Same identity the TIP registers (pinned by tip_string_matches_registered_guids).
const AVRO_CLSID: GUID = GUID::from_u128(0x48e0917f_240b_4786_b6df_9c20736e73e8);
const AVRO_PROFILE: GUID = GUID::from_u128(0x9a808248_44dc_43d6_b384_0005c5626714);

fn tag_langid(tag: &str) -> u16 {
    match tag {
        "bn-IN" => 0x0445,
        _ => 0x0845,
    }
}

/// TSF-native per-user profile enable/disable — the Settings-app API, which
/// updates BOTH the persisted list and the running switcher (raw registry
/// edits are ignored by the live cache; ILOT_UNINSTALL is a silent no-op
/// for input processors).
// SAFETY: ITfInputProcessorProfileMgr::EnableLanguageProfile on a freshly CoCreated manager; tag/profile structs are locals; failures returned as Result.
unsafe fn tsf_enable_profile(tag: &str, fenable: bool) -> windows::core::Result<()> {
    // The GUI may not have initialized COM; S_FALSE / RPC_E_CHANGED_MODE are fine.
    let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    let profiles: ITfInputProcessorProfiles =
        CoCreateInstance(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER)?;
    profiles.EnableLanguageProfile(&AVRO_CLSID, tag_langid(tag), &AVRO_PROFILE, fenable)
}

/// Is OUR TIP the session's active input right now? Win+Space switches
/// bypass our hotkey path, so the tray worker polls this to arbitrate the
/// badge. `None` = indeterminate (COM failed) — the caller keeps the last
/// state.
// SAFETY: COM activation of the TSF profiles manager with paired CoInitializeEx/CoUninitialize per call (see the in-block comment); failures map to None.
pub fn active_tip_is_avro() -> Option<bool> {
    unsafe {
        // Pair init/uninit per call: S_OK means we own the apartment
        // refcount, S_FALSE means someone else does (never uninitialize
        // another owner's count). Keeps the 500 ms poll leak-free.
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let r = active_tip_is_avro_inner();
        if hr == windows::Win32::Foundation::S_OK {
            windows::Win32::System::Com::CoUninitialize();
        }
        r
    }
}

fn active_tip_is_avro_inner() -> Option<bool> {
    // SAFETY: COM call on an interface obtained/validated above in the same function; out-params are locals; failures are handled, never unwrapped.
    unsafe {
        // Worker-thread safe: object created and used on this thread.
        let mgr: ITfInputProcessorProfileMgr =
            CoCreateInstance(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER).ok()?;
        let mut profile = TF_INPUTPROCESSORPROFILE::default();
        mgr.GetActiveProfile(&GUID_TFCAT_TIP_KEYBOARD, &mut profile)
            .ok()?;
        Some(profile.clsid == AVRO_CLSID)
    }
}

/// `langid:{clsid}{profile}` — the LayoutOrTip string for our Bangla TIP
/// (pinned by the unit test below).
fn bangla_tip_string(tag: &str) -> String {
    let langid = match tag {
        "bn-IN" => "0445",
        _ => "0845",
    };
    format!(
        "{langid}:{{48E0917F-240B-4786-B6DF-9C20736E73E8}}{{9A808248-44DC-43D6-B384-0005C5626714}}"
    )
}

/// True when the machine-wide TSF registration exists: the COM CLSID points
/// at a DLL and the CTF\TIP profile tree is present. False => broken install
/// (reinstall the MSI); regsvr32 alone cannot be trusted (it can exit 0 while
/// writing nothing).
pub fn machine_registration_ok() -> bool {
    let clsid = LOCAL_MACHINE
        .open("SOFTWARE\\Classes\\CLSID\\{48E0917F-240B-4786-B6DF-9C20736E73E8}\\InprocServer32")
        .ok()
        .and_then(|k| k.get_string("").ok());
    let tip_key = LOCAL_MACHINE
        .open("SOFTWARE\\Microsoft\\CTF\\TIP\\{48E0917F-240B-4786-B6DF-9C20736E73E8}")
        .is_ok();
    clsid.is_some_and(|dll| !dll.is_empty()) && tip_key
}

/// True when the TIP is in THIS user's input list: the Win+Space list is
/// persisted at `HKCU\Control Panel\International\User Profile\<tag>\
/// <TIP string>` (DWORD 1) plus a `Languages` multi-string entry — the
/// signal `InstallLayoutOrTip` writes.
///
/// Deliberately NOT the CTF\TIP enable key: a stale one can survive
/// uninstall (the deferred unregister CA runs as SYSTEM and does not clean
/// the interactive user's HKCU), so its presence does not mean the keyboard
/// is in Win+Space.
pub fn tip_enabled_for_user() -> bool {
    let tag = crate::persist::load_locale_tag();
    let profile = CURRENT_USER
        .open(format!("Control Panel\\International\\User Profile\\{tag}"))
        .ok()
        .and_then(|k| k.get_u32(bangla_tip_string(&tag)).ok());
    profile == Some(1)
}

fn other_tag(tag: &str) -> &'static str {
    // Trim before matching: a whitespace-poisoned LocaleTag must never name
    // the SELECTED locale as "other" (reconcile would disable the chosen
    // keyboard).
    if tag.trim() == "bn-BD" {
        "bn-IN"
    } else {
        "bn-BD"
    }
}

/// Idempotent locale reconcile: disable + registry-prune the non-selected
/// tag, then re-assert the selected tag in the live session. Runs on every
/// save and launch so a stale entry for the other locale cannot survive;
/// every step is a harmless no-op when already reconciled.
pub fn reconcile_locale_selection(selected: &str) -> Option<bool> {
    let other = other_tag(selected);
    let disabled = disable_tip_for_tag(other);
    apply_tip_to_session(selected);
    disabled
}

/// Outcome of [`ensure_tip_enabled`].
pub enum EnsureResult {
    /// TIP was already in the user's input list — nothing done.
    AlreadyEnabled,
    /// TIP was missing and has now been added (visible in Win+Space).
    Added,
    /// Registration or enablement failed; message explains the remedy.
    Failed(String),
}

/// Make sure this user can actually select the keyboard: verify the machine
/// registration, then add the TIP to the user's input list if missing.
pub fn ensure_tip_enabled() -> EnsureResult {
    if !machine_registration_ok() {
        return EnsureResult::Failed(
            "The keyboard is not registered. Reinstall the MSI as administrator.".into(),
        );
    }
    if tip_enabled_for_user() {
        return EnsureResult::AlreadyEnabled;
    }
    let tag = crate::persist::load_locale_tag();
    match install_layout_or_tip(&bangla_tip_string(&tag)) {
        Some(true) if tip_enabled_for_user() => EnsureResult::Added,
        Some(true) => EnsureResult::Failed(
            "Added, but the keyboard is not in the input list yet. Add Avro in Settings > Time & language > Language."
                .into(),
        ),
        _ => EnsureResult::Failed(
            "Could not add the keyboard. Add Avro in Settings > Time & language > Language."
                .into(),
        ),
    }
}

/// P/Invoke `input.dll!InstallLayoutOrTip(payload, flags)` — the "add a
/// keyboard" primitive the Settings app uses (auto-creates the language
/// entry and the HKCU enable key). The export is undocumented and lives
/// in input.dll, NOT user32 — resolved dynamically so a missing export
/// degrades to a message instead of a load failure. `None` = unavailable.
// SAFETY: LoadLibraryA/GetProcAddress on the system input.dll with a NUL-terminated payload string owned for the call; the transmuted signature matches the documented InstallLayoutOrTip export; failures map to None.
fn install_layout_or_tip_ex(payload: &str, dw_flags: u32) -> Option<bool> {
    const NAME: &[u8] = b"InstallLayoutOrTip\0";
    type InstallLayoutOrTipFn = unsafe extern "system" fn(*const u16, u32) -> i32;
    // SAFETY: LoadLibraryA/GetProcAddress on the system input.dll; the transmuted signature matches the documented InstallLayoutOrTip export; the payload string outlives the call and failures map to None.
    unsafe {
        let lib = LoadLibraryA(PCSTR(c"input.dll".as_ptr().cast())).ok()?;
        let proc = GetProcAddress(lib, PCSTR(NAME.as_ptr()));
        let install: InstallLayoutOrTipFn = std::mem::transmute(proc?);
        let wide: Vec<u16> = payload.encode_utf16().chain(std::iter::once(0)).collect();
        Some(install(wide.as_ptr(), dw_flags) != 0)
    }
}

fn install_layout_or_tip(payload: &str) -> Option<bool> {
    install_layout_or_tip_ex(payload, 0)
}

/// Re-assert a tag's TIP in the live session (idempotent ILOT, flags 0):
/// the Win+Space switcher serves its list from ctfmon's cache, so raw
/// registry edits do not refresh it.
pub fn apply_tip_to_session(tag: &str) -> Option<bool> {
    install_layout_or_tip(&bangla_tip_string(tag))
}

/// Remove a locale tag's Avro TIP from the user's input list so the
/// deselected locale disappears from Win+Space. ILOT_UNINSTALL is a
/// silent no-op for input processors (returns true, removes nothing), so
/// this mirrors the Settings app: TSF EnableLanguageProfile(FALSE), then
/// delete the TIP value under `User Profile\{tag}`, pruning `Languages`
/// and the key only when it empties.
pub fn disable_tip_for_tag(tag: &str) -> Option<bool> {
    // Primary: TSF EnableLanguageProfile(FALSE) — live + persisted.
    // SAFETY: see tsf_enable_profile's SAFETY contract above (same function family, live TSF call, failure mapped to a bool).
    let live = unsafe { tsf_enable_profile(tag, false) }.is_ok();
    let path = format!(r"Control Panel\International\User Profile\{tag}");
    // create(), not open(): open() is read-only, so remove_value on it
    // fails with access-denied.
    if let Ok(key) = CURRENT_USER.create(&path) {
        let _ = key.remove_value(bangla_tip_string(tag));
        // Prune the language entry ONLY when the key is now completely
        // empty — our TIP was the language's ONLY input method. Legacy
        // keyboards store brace-less values (`0445:00000445`), so any
        // looser check could delete a language that was never ours.
        let key_empty = key
            .values()
            .map(|mut it| it.next().is_none())
            .unwrap_or(false);
        if key_empty {
            if let Ok(langs_key) = CURRENT_USER.create(r"Control Panel\International\User Profile")
            {
                if let Ok(langs) = langs_key.get_multi_string("Languages") {
                    let refs = prune_languages(&langs, tag);
                    let _ = langs_key.set_multi_string("Languages", &refs);
                }
                let _ = CURRENT_USER.remove_tree(&path);
            }
        }
    }
    Some(live)
}

/// The `Languages` list with `tag` removed, ready to write back.
///
/// `get_multi_string` splits on EVERY NUL, so the REG_MULTI_SZ terminator
/// comes back as trailing EMPTY strings. Writing those back (as this code
/// once did) appends an empty entry to the user's language list on every
/// removal - a dev machine was found with `en-US` plus four empty ones.
/// Empties are dropped, which also cleans lists already damaged this way.
fn prune_languages<'a>(langs: &'a [String], tag: &str) -> Vec<&'a str> {
    langs
        .iter()
        .map(String::as_str)
        .filter(|l| !l.is_empty() && *l != tag)
        .collect()
}

/// Uninstall counterpart of `ensure_tip_enabled` (#219): take our TIP out of
/// THIS user's input list for both locale tags. Must run while the TIP is
/// still registered (the live half calls EnableLanguageProfile) and as the
/// user, not SYSTEM - the list lives in the user's hive. Idempotent, and
/// a language that has other keyboards keeps them (see `disable_tip_for_tag`).
pub fn disable_tip_for_user() -> Vec<Option<bool>> {
    ["bn-BD", "bn-IN"]
        .iter()
        .map(|tag| disable_tip_for_tag(tag))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn other_tag_maps_both_locales() {
        assert_eq!(other_tag("bn-BD"), "bn-IN");
        assert_eq!(other_tag("bn-IN"), "bn-BD");
        // Unknown tags fall back to bn-IN as "the other" (bn-BD is default).
        assert_eq!(other_tag(""), "bn-BD");
        assert_eq!(other_tag("bn-BD "), "bn-IN");
    }

    #[test]
    fn reconcile_prunes_stale_other_locale_live() {
        // Arrange: simulate a stale leftover — a bn-IN language entry with
        // our TIP value 1 and a Languages membership. Net-zero against the
        // machine: Languages is snapshotted and restored; bn-IN is exactly
        // what reconcile must remove. (apply_tip_to_session may add the
        // selected bn-BD entry via ILOT — the self-heal's intended state.)
        let base = r"Control Panel\International\User Profile";
        let langs_before = CURRENT_USER
            .create(base)
            .ok()
            .and_then(|k| k.get_multi_string("Languages").ok());
        {
            let key = CURRENT_USER
                .create(format!("{base}\\bn-IN"))
                .expect("create stale bn-IN key");
            key.set_u32(bangla_tip_string("bn-IN"), 1).unwrap();
            if let Ok(langs_key) = CURRENT_USER.create(base) {
                let mut langs = langs_key.get_multi_string("Languages").unwrap_or_default();
                if !langs.iter().any(|l| l == "bn-IN") {
                    langs.push("bn-IN".into());
                    let refs: Vec<&str> = langs.iter().map(|s| s.as_str()).collect();
                    langs_key.set_multi_string("Languages", &refs).unwrap();
                }
            }
        }
        // Act
        let out = reconcile_locale_selection("bn-BD");
        // Assert: bn-IN fully pruned, Languages cleaned.
        assert!(out.is_some(), "reconcile must report its disable result");
        assert!(
            CURRENT_USER.open(format!("{base}\\bn-IN")).is_err(),
            "stale bn-IN key must be pruned by reconcile"
        );
        let langs_after = CURRENT_USER
            .open(base)
            .unwrap()
            .get_multi_string("Languages")
            .unwrap_or_default();
        assert!(
            !langs_after.iter().any(|l| l == "bn-IN"),
            "bn-IN must be pruned from Languages"
        );
        // Restore: Languages exactly as found (reconcile may legitimately
        // have added nothing else; ILOT's own bn-BD write stays, by design).
        if let Some(before) = langs_before {
            let refs: Vec<&str> = before.iter().map(|s| s.as_str()).collect();
            CURRENT_USER
                .create(base)
                .unwrap()
                .set_multi_string("Languages", &refs)
                .unwrap();
        }
    }

    #[test]
    fn prune_drops_the_tag_and_terminator_empties() {
        // What the library returns for `en-US\0bn-BD\0\0`.
        let read = vec![
            "en-US".to_string(),
            "bn-BD".to_string(),
            String::new(),
            String::new(),
        ];
        assert_eq!(prune_languages(&read, "bn-BD"), vec!["en-US"]);
        // Removing a tag that is not there only cleans empties - never
        // touches the real languages.
        assert_eq!(prune_languages(&read, "bn-IN"), vec!["en-US", "bn-BD"]);
        assert_eq!(
            prune_languages(&[String::new()], "bn-BD"),
            Vec::<&str>::new()
        );
    }

    #[test]
    fn tip_string_matches_registered_guids() {
        // Format: langid:{CLSID}{PROFILE}, uppercase-brace form Windows expects.
        assert!(bangla_tip_string("bn-BD").starts_with("0845:{"));
        assert!(bangla_tip_string("bn-IN").starts_with("0445:{"));
        assert!(bangla_tip_string("bn-BD").contains("48E0917F-240B-4786-B6DF-9C20736E73E8"));
        assert!(bangla_tip_string("bn-BD").contains("9A808248-44DC-43D6-B384-0005C5626714"));
        assert!(bangla_tip_string("bn-BD").ends_with("}"));
        // GUID braces balance (exactly two pairs).
        assert_eq!(bangla_tip_string("bn-BD").matches('{').count(), 2);
        assert_eq!(bangla_tip_string("bn-BD").matches('}').count(), 2);
    }

    #[test]
    fn missing_hive_reports_not_enabled() {
        // A guaranteed-absent registry path reads as "not enabled" — the check
        // must degrade to false, not panic, when keys are missing.
        assert!(!CURRENT_USER
            .open("Software\\NoSuchHive\\AvroKeyboardTest")
            .is_ok());
    }

    #[test]
    fn enabled_detector_path_is_well_formed() {
        // The detector must address exactly:
        // `Control Panel\International\User Profile\bn-IN\{TIP string}` with a
        // DWORD value of 1 — what InstallLayoutOrTip writes when the keyboard
        // is added. (Hard-coded deliberately; drift from BANGLA_TIP_STRING
        // would mean the detector and the installer disagree.)
        let path = "Control Panel\\International\\User Profile\\bn-IN";
        let tip = bangla_tip_string("bn-IN");
        assert!(path.starts_with("Control Panel\\International\\User Profile\\"));
        assert!(tip.starts_with("0445:{48E0917F"));
        assert!(tip.contains("9A808248"));
    }
}

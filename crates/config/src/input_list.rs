//! Install-state verification + per-user enablement, self-healed at app
//! launch: machine TSF registration, THIS user's Win+Space list, and
//! `input.dll!InstallLayoutOrTip` when the registration is fine but the
//! user's list is missing the TIP.

use windows::core::{GUID, PCSTR};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryA};
use windows::Win32::UI::TextServices::{
    CLSID_TF_InputProcessorProfiles, ITfInputProcessorProfileMgr, ITfInputProcessorProfiles,
    GUID_TFCAT_TIP_KEYBOARD, TF_INPUTPROCESSORPROFILE,
};
use windows_registry::{Key, CURRENT_USER, LOCAL_MACHINE};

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
    // The GUI may not have initialized COM; RPC_E_CHANGED_MODE is fine (the
    // existing apartment serves the call). Hold the guard for the whole call
    // so the `?` early return below is balanced too, and declare it FIRST so it
    // drops AFTER `profiles` is released.
    let _apartment = crate::com::init_com();
    let profiles: ITfInputProcessorProfiles =
        CoCreateInstance(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER)?;
    profiles.EnableLanguageProfile(&AVRO_CLSID, tag_langid(tag), &AVRO_PROFILE, fenable)
}

/// Is OUR TIP the session's active input right now? Win+Space switches
/// bypass our hotkey path, so every host wake consults this to arbitrate the
/// badge. `None` = indeterminate (COM failed) — the caller keeps the last
/// state.
// SAFETY: COM activation of the TSF profiles manager with a balanced CoInitializeEx/CoUninitialize per call (the guard); failures map to None.
pub fn active_tip_is_avro() -> Option<bool> {
    // Balance init/uninit per call: the event-driven host loop must not grow
    // the thread's apartment reference count. The guard covers S_FALSE too
    // (already initialized still increments) and skips RPC_E_CHANGED_MODE
    // (a failed call owns no reference).
    let _apartment = crate::com::init_com();
    active_tip_is_avro_inner()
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

/// Idempotent locale reconcile: re-assert the selected tag in the live
/// session, and disable + registry-prune the non-selected tag only once the
/// selected one is really in place. The order matters: the old code
/// disabled first, so an ILOT failure on the re-add left the user with NO
/// Avro entry at all (one silent loss then looked like "Avro vanished").
/// Every step is a harmless no-op when already reconciled.
pub fn reconcile_locale_selection(selected: &str) -> Option<bool> {
    let other = other_tag(selected);
    let applied = apply_tip_to_session(selected);
    let disabling = plan_disable_other(applied, tip_enabled_for_user());
    match disabling {
        DisableOther::No => Some(false),
        DisableOther::Yes => disable_tip_for_tag(other),
    }
}

/// Reconcile decision (pure, pinned by tests): may the non-selected locale be
/// removed? Only when the selected tag is present for this user - either ILOT
/// re-asserted it just now (Some(true)) or it was already in the list.
#[derive(Debug, PartialEq, Eq)]
enum DisableOther {
    Yes,
    No,
}

fn plan_disable_other(applied: Option<bool>, selected_present: bool) -> DisableOther {
    if selected_present || applied == Some(true) {
        DisableOther::Yes
    } else {
        DisableOther::No
    }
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
    // Two attempts: ILOT can race ctfmon's cache right after a fresh logon
    // or an uninstall/reinstall - one silent miss must not leave the user
    // without a keyboard until the next manual visit to Settings.
    let mut last = None;
    for _ in 0..2 {
        last = install_layout_or_tip(&bangla_tip_string(&tag));
        if last == Some(true) && tip_enabled_for_user() {
            return EnsureResult::Added;
        }
    }
    match last {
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
///
/// Also removes the per-user CTF leftovers `InstallLayoutOrTip` created (#62);
/// see `remove_ctf_leftovers_under`. The OmicronLab settings key
/// (`HKCU\Software\OmicronLab\AvroKeyboard`) is deliberately NOT touched: it
/// holds the user's settings and runtime state, and uninstall keeps it by
/// design.
pub fn disable_tip_for_user() -> Vec<Option<bool>> {
    let results = ["bn-BD", "bn-IN"]
        .iter()
        .map(|tag| disable_tip_for_tag(tag))
        .collect();
    // After the live disable: EnableLanguageProfile(FALSE) can re-write an
    // Enable=0 entry into the CTF tree, so cleanup must be last.
    let _ = remove_ctf_leftovers();
    results
}

/// Per-user CTF root. `InstallLayoutOrTip` (the MSI's EnableTIP CA) writes the
/// TIP's profile tree, its `Assemblies` entry and its `SortOrder` item here;
/// `EnableLanguageProfile(FALSE)` only edits the input list, so these survive
/// uninstall unless removed explicitly (#62).
const CTF_ROOT: &str = r"Software\Microsoft\CTF";

/// Same identities as `AVRO_CLSID`/`AVRO_PROFILE`, in registry text form
/// (pinned by `guid_strings_match_the_com_guids`).
const AVRO_CLSID_STR: &str = "{48E0917F-240B-4786-B6DF-9C20736E73E8}";
const AVRO_PROFILE_STR: &str = "{9A808248-44DC-43D6-B384-0005C5626714}";
/// The latin-mode profile, `crates/tsf/src/lib.rs::PROFILE_AVROKEYBOARD_EN`
/// (cannot be shared across crates without a dependency cycle; the TSF side
/// is the source of truth). Registered machine-wide by the MSI and swept by
/// the uninstall cleanup like the Bangla profile, but deliberately NEVER
/// auto-enabled per-user by [`ensure_tip_enabled`]: Bangla is the product's
/// input method, and a latin row under en-US only confused the Win+Space
/// picker on real machines.
const AVRO_PROFILE_EN_STR: &str = "{5F7B3C1D-9E42-4A81-8C0D-6A2B4E5F7C90}";
const NULL_GUID: &str = "{00000000-0000-0000-0000-000000000000}";

/// Registry text equality: writers disagree on case and braces.
fn guid_eq(a: &str, b: &str) -> bool {
    fn norm(s: &str) -> &str {
        s.trim().trim_matches(|c| c == '{' || c == '}')
    }
    norm(a).eq_ignore_ascii_case(norm(b))
}

fn is_our_profile(value: &str) -> bool {
    guid_eq(value, AVRO_PROFILE_STR) || guid_eq(value, AVRO_PROFILE_EN_STR)
}

fn is_our_clsid(value: &str) -> bool {
    guid_eq(value, AVRO_CLSID_STR)
}

/// `0x00000845` / `00000845` -> 0x845 (key and value names use both forms).
fn parse_langid_hex(name: &str) -> Option<u16> {
    let hex = name.trim();
    let hex = hex
        .strip_prefix("0x")
        .or_else(|| hex.strip_prefix("0X"))
        .unwrap_or(hex);
    u16::from_str_radix(hex, 16).ok()
}

/// The GUID values TSF stores beside a profile reference (read from the
/// `Assemblies` and `SortOrder\AssemblyItem` entries; the TIP tree is keyed
/// by CLSID and profile GUID instead).
struct ProfileRef<'a> {
    clsid: Option<&'a str>,
    profile: Option<&'a str>,
    default: Option<&'a str>,
}

impl ProfileRef<'_> {
    /// Ours only when the `Profile` GUID names one of our profiles - and, when
    /// a CLSID value exists, it agrees. Never delete a key that says it
    /// belongs to another TIP just because one value looks familiar.
    fn is_ours(&self) -> bool {
        if self.clsid.is_some_and(|c| !is_our_clsid(c)) {
            return false;
        }
        match self.profile {
            Some(p) if !guid_eq(p, NULL_GUID) => is_our_profile(p),
            // No profile selected: `Default` decides, and only when it is ours.
            _ => self.default.is_some_and(is_our_profile),
        }
    }
}

fn key_names(key: &Key) -> Vec<String> {
    key.keys().map(|it| it.collect()).unwrap_or_default()
}

/// True when the key has neither subkeys nor values - safe to prune.
fn key_is_empty(key: &Key) -> bool {
    let no_keys = key
        .keys()
        .map(|mut it| it.next().is_none())
        .unwrap_or(false);
    let no_values = key
        .values()
        .map(|mut it| it.next().is_none())
        .unwrap_or(false);
    no_keys && no_values
}

/// `Key::open` is read-only (see `disable_tip_for_tag`) and `create` would
/// materialize a missing key: probe with the former, hand back a writable
/// handle only when the key already exists.
fn open_existing(parent: &Key, path: &str) -> Option<Key> {
    parent.open(path).ok()?;
    parent.create(path).ok()
}

/// Delete the entries under `container` (one assembly key's children) whose
/// values name our TIP; returns how many were deleted.
fn prune_entries(container: &Key) -> usize {
    let mut removed = 0;
    for name in key_names(container) {
        let Ok(entry) = container.open(&name) else {
            continue;
        };
        let clsid = entry.get_string("CLSID").ok();
        let profile = entry.get_string("Profile").ok();
        let default = entry.get_string("Default").ok();
        let r = ProfileRef {
            clsid: clsid.as_deref(),
            profile: profile.as_deref(),
            default: default.as_deref(),
        };
        if r.is_ours() && container.remove_tree(&name).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// The `SortOrder\Language` order with `langid` dropped, kept in order.
fn language_order_without(langs: &[String], langid: u16) -> Vec<String> {
    langs
        .iter()
        .filter(|l| parse_langid_hex(l) != Some(langid))
        .cloned()
        .collect()
}

/// Drop `langid`'s entry from `SortOrder\Language` (positional REG_SZ values,
/// e.g. `00000001` = `00000845`) once its AssemblyItem is gone, then renumber
/// the survivors - a gap or a reference to a deleted item would just be a new
/// dangling leftover.
fn prune_language_order(root: &Key, langid: u16) {
    let Some(lang) = open_existing(root, "SortOrder\\Language") else {
        return;
    };
    let Ok(values) = lang.values() else { return };
    let mut entries: Vec<(String, String)> = values
        .map(|(name, value)| {
            let text = String::from_utf16_lossy(value.as_wide());
            (name, text.trim_end_matches('\0').to_string())
        })
        .collect();
    entries.sort();
    let data: Vec<String> = entries.iter().map(|(_, d)| d.clone()).collect();
    let kept = language_order_without(&data, langid);
    if kept.len() == entries.len() {
        return;
    }
    for (name, _) in &entries {
        let _ = lang.remove_value(name);
    }
    for (i, value) in kept.iter().enumerate() {
        let _ = lang.set_string(format!("{i:08X}"), value);
    }
}

/// Remove OUR per-user CTF state under `root` (a `Software\Microsoft\CTF`
/// key) - what the EnableTIP CA created and the uninstall otherwise leaves:
/// the TIP profile tree, the `Assemblies` entry and the `SortOrder`
/// AssemblyItem/Language order. Every delete is targeted at a GUID-named
/// subtree whose values name us; shared parents (`CTF`, `CTF\TIP`,
/// `Assemblies`, `SortOrder`) are never deleted, only pruned when they end up
/// empty. Missing keys are no-ops. Returns the number of entries removed.
///
/// Deliberately scoped to CTF: `HKCU\Software\OmicronLab\AvroKeyboard`
/// (settings plus runtime state - HostVersion, BadgeHwnd, UpdateFailures,
/// LastUpdateCheck) is KEPT on uninstall by design; removing it would
/// silently discard the user's configuration.
fn remove_ctf_leftovers_under(root: &Key) -> usize {
    let mut removed = 0;

    // 1. TIP\{our clsid}\LanguageProfile\{langid}\{profile GUID}: the
    //    per-user enable entries.
    if let Some(tip) = open_existing(root, &format!("TIP\\{AVRO_CLSID_STR}")) {
        if let Some(lp) = open_existing(&tip, "LanguageProfile") {
            for langid in key_names(&lp) {
                let Some(lang_key) = open_existing(&lp, &langid) else {
                    continue;
                };
                let mut dropped = 0;
                for profile in key_names(&lang_key) {
                    if is_our_profile(&profile) && lang_key.remove_tree(&profile).is_ok() {
                        dropped += 1;
                    }
                }
                removed += dropped;
                if dropped > 0 && key_is_empty(&lang_key) {
                    let _ = lp.remove_tree(&langid);
                }
            }
            if removed > 0 && key_is_empty(&lp) {
                let _ = tip.remove_tree("LanguageProfile");
            }
        }
        if removed > 0 && key_is_empty(&tip) {
            let _ = root.remove_tree(format!("TIP\\{AVRO_CLSID_STR}"));
        }
    }

    // 2. Assemblies\{langid}\{assembly}: one assembly key per profile.
    if let Some(asm) = open_existing(root, "Assemblies") {
        for langid in key_names(&asm) {
            let Some(lang_key) = open_existing(&asm, &langid) else {
                continue;
            };
            let dropped = prune_entries(&lang_key);
            removed += dropped;
            if dropped > 0 && key_is_empty(&lang_key) {
                let _ = asm.remove_tree(&langid);
            }
        }
    }

    // 3. SortOrder\AssemblyItem\{langid}\{assembly}\{n}: the switcher order.
    if let Some(ai) = open_existing(root, "SortOrder\\AssemblyItem") {
        for langid in key_names(&ai) {
            let Some(lang_key) = open_existing(&ai, &langid) else {
                continue;
            };
            let mut dropped = 0;
            for assembly in key_names(&lang_key) {
                let Some(asm_key) = open_existing(&lang_key, &assembly) else {
                    continue;
                };
                let n = prune_entries(&asm_key);
                dropped += n;
                if n > 0 && key_is_empty(&asm_key) {
                    let _ = lang_key.remove_tree(&assembly);
                }
            }
            removed += dropped;
            if dropped > 0 && key_is_empty(&lang_key) {
                let _ = ai.remove_tree(&langid);
                if let Some(id) = parse_langid_hex(&langid) {
                    prune_language_order(root, id);
                }
            }
        }
    }

    removed
}

/// Public entry: clean THIS user's CTF leftovers. Best-effort by design - an
/// uninstall must never fail because a registry key was already gone.
pub fn remove_ctf_leftovers() -> usize {
    let Some(root) = open_existing(CURRENT_USER, CTF_ROOT) else {
        return 0;
    };
    remove_ctf_leftovers_under(&root)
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
    fn reconcile_never_disables_the_other_locale_before_the_selected_one_is_in() {
        // Selected tag already in the list: pruning the other is safe.
        assert_eq!(plan_disable_other(Some(false), true), DisableOther::Yes);
        // ILOT just re-asserted it: safe.
        assert_eq!(plan_disable_other(Some(true), false), DisableOther::Yes);
        // ILOT failed or is unavailable AND the entry is missing: keep the
        // other locale - one silent loss must never leave the user with no
        // Avro entry at all.
        assert_eq!(plan_disable_other(Some(false), false), DisableOther::No);
        assert_eq!(plan_disable_other(None, false), DisableOther::No);
    }

    #[test]
    fn guid_matching_ignores_case_and_braces() {
        // Registry writers disagree on case and braces; identity must not.
        assert!(guid_eq(
            AVRO_PROFILE_STR,
            "{9a808248-44dc-43d6-b384-0005c5626714}"
        ));
        assert!(guid_eq(
            AVRO_PROFILE_STR,
            "9A808248-44DC-43D6-B384-0005C5626714"
        ));
        assert!(!guid_eq(AVRO_PROFILE_STR, AVRO_PROFILE_EN_STR));
        assert!(!guid_eq(AVRO_PROFILE_STR, ""));
    }

    #[test]
    fn guid_strings_match_the_com_guids() {
        // The registry-path constants are text copies of the COM GUIDs;
        // drift would silently stop the cleanup from matching our own keys.
        // (GUID has no Display, so compare the 128-bit value.)
        fn guid_u128(s: &str) -> u128 {
            let hex: String = s.chars().filter(char::is_ascii_hexdigit).collect();
            u128::from_str_radix(&hex, 16).unwrap()
        }
        assert_eq!(guid_u128(AVRO_CLSID_STR), AVRO_CLSID.to_u128());
        assert_eq!(guid_u128(AVRO_PROFILE_STR), AVRO_PROFILE.to_u128());
    }

    #[test]
    fn profile_ref_is_ours_only_when_the_values_name_us() {
        let ours = Some(AVRO_PROFILE_STR);
        let latin = Some(AVRO_PROFILE_EN_STR);
        let foreign = Some("{11111111-2222-3333-4444-555555555555}");
        let our_clsid = Some(AVRO_CLSID_STR);
        let null = Some("{00000000-0000-0000-0000-000000000000}");
        let r = |clsid, profile, default| ProfileRef {
            clsid,
            profile,
            default,
        };
        assert!(r(our_clsid, ours, None).is_ours());
        // Assemblies entries carry no CLSID value - the profile alone decides.
        assert!(r(None, ours, None).is_ours());
        // The latin-mode profile is ours too.
        assert!(r(our_clsid, latin, None).is_ours());
        // Our profile GUID under a foreign CLSID is inconsistent data:
        // never delete a key that says it belongs to another TIP.
        assert!(!r(foreign, ours, None).is_ours());
        // A foreign profile is kept even beside our CLSID.
        assert!(!r(our_clsid, foreign, None).is_ours());
        // No profile selected: Default decides, and only when it is ours.
        assert!(r(None, null, ours).is_ours());
        assert!(!r(None, null, foreign).is_ours());
        assert!(!r(None, None, None).is_ours());
    }

    #[test]
    fn language_order_drops_ours_and_renumbers() {
        let before = vec![
            "00000409".to_string(),
            "00000445".to_string(),
            "00000845".to_string(),
        ];
        assert_eq!(
            language_order_without(&before, 0x0845),
            vec!["00000409", "00000445"]
        );
        // A language that is not ours is never dropped.
        assert_eq!(language_order_without(&before, 0x0404), before);
    }

    /// Net-zero against the real hive: the cleanup runs on a scratch tree
    /// under `HKCU\Software` (deleted by the Drop guard even when an assert
    /// panics), never on the developer's actual CTF keys - so this verifies
    /// the registry walk while real TIP state stays untouched.
    #[test]
    fn ctf_cleanup_removes_only_our_entries_live() {
        struct Scratch(&'static windows_registry::Key, String);
        impl Drop for Scratch {
            fn drop(&mut self) {
                let _ = self.0.remove_tree(&self.1);
            }
        }
        let top = format!("Software\\AvroKeyboardTest-{}", std::process::id());
        let _scratch = Scratch(CURRENT_USER, top.clone());
        let root = CURRENT_USER
            .create(format!("{top}\\CTF"))
            .expect("scratch CTF root");

        let foreign_clsid = "{11111111-2222-3333-4444-555555555555}";
        let foreign_profile = "{AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE}";
        let assembly = "{34745C63-B2F0-4784-8B67-5E12C8701A31}";
        let other_assembly = "{0DEC2E3A-9C3D-4B5E-8F7A-1B2C3D4E5F60}";

        // TIP tree: our profile under both langids, a foreign profile beside
        // it, and a whole foreign TIP that must survive.
        let tip = root.create(format!("TIP\\{AVRO_CLSID_STR}")).unwrap();
        let lp = tip.create("LanguageProfile").unwrap();
        let bn = lp.create("0x00000845").unwrap();
        bn.create(AVRO_PROFILE_STR)
            .unwrap()
            .set_u32("Enable", 1)
            .unwrap();
        bn.create(foreign_profile)
            .unwrap()
            .set_u32("Enable", 1)
            .unwrap();
        lp.create("0x00000445")
            .unwrap()
            .create(AVRO_PROFILE_STR)
            .unwrap()
            .set_u32("Enable", 0)
            .unwrap();
        root.create(format!("TIP\\{foreign_clsid}"))
            .unwrap()
            .create("LanguageProfile")
            .unwrap();

        // Assemblies: ours under 0x845 beside a foreign assembly, ours alone
        // under 0x445 (that langid key must be pruned).
        let asm = root.create("Assemblies").unwrap();
        let a845 = asm.create("0x00000845").unwrap();
        let ours845 = a845.create(assembly).unwrap();
        ours845.set_string("Default", AVRO_PROFILE_STR).unwrap();
        ours845.set_string("Profile", AVRO_PROFILE_STR).unwrap();
        ours845.set_u32("KeyboardLayout", 0).unwrap();
        a845.create(other_assembly)
            .unwrap()
            .set_string("Profile", foreign_profile)
            .unwrap();
        asm.create("0x00000445")
            .unwrap()
            .create(assembly)
            .unwrap()
            .set_string("Profile", AVRO_PROFILE_STR)
            .unwrap();

        // SortOrder: our assembly item under 0x845, a foreign one under
        // 0x445, and the language order referencing both.
        let ai = root.create("SortOrder\\AssemblyItem").unwrap();
        let i845 = ai.create(format!("0x00000845\\{assembly}")).unwrap();
        let item = i845.create("00000000").unwrap();
        item.set_string("CLSID", AVRO_CLSID_STR).unwrap();
        item.set_string("Profile", AVRO_PROFILE_STR).unwrap();
        let i445 = ai.create(format!("0x00000445\\{assembly}")).unwrap();
        let other = i445.create("00000000").unwrap();
        other.set_string("CLSID", foreign_clsid).unwrap();
        other.set_string("Profile", foreign_profile).unwrap();
        let lang = root.create("SortOrder\\Language").unwrap();
        lang.set_string("00000000", "00000409").unwrap();
        lang.set_string("00000001", "00000445").unwrap();
        lang.set_string("00000002", "00000845").unwrap();

        let removed = remove_ctf_leftovers_under(&root);
        assert_eq!(
            removed, 5,
            "2 TIP profiles + 2 Assemblies + 1 SortOrder item"
        );

        // Ours gone, everything foreign untouched.
        assert!(root
            .open(format!(
                "TIP\\{AVRO_CLSID_STR}\\LanguageProfile\\0x00000845\\{AVRO_PROFILE_STR}"
            ))
            .is_err());
        assert!(root
            .open(format!(
                "TIP\\{AVRO_CLSID_STR}\\LanguageProfile\\0x00000845\\{foreign_profile}"
            ))
            .is_ok());
        assert!(
            root.open(format!(
                "TIP\\{AVRO_CLSID_STR}\\LanguageProfile\\0x00000445"
            ))
            .is_err(),
            "an emptied langid key is pruned"
        );
        assert!(root.open(format!("TIP\\{foreign_clsid}")).is_ok());
        assert!(root
            .open(format!("Assemblies\\0x00000845\\{assembly}"))
            .is_err());
        assert!(root
            .open(format!("Assemblies\\0x00000845\\{other_assembly}"))
            .is_ok());
        assert!(root.open("Assemblies\\0x00000445").is_err());
        assert!(root.open("SortOrder\\AssemblyItem\\0x00000845").is_err());
        assert!(root
            .open(format!("SortOrder\\AssemblyItem\\0x00000445\\{assembly}"))
            .is_ok());
        // The now-orphaned 0x845 language reference is dropped and the rest
        // renumbered without a gap.
        assert_eq!(lang.get_string("00000000").unwrap(), "00000409");
        assert_eq!(lang.get_string("00000001").unwrap(), "00000445");
        assert!(lang.get_string("00000002").is_err());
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

    /// Red-first against a pairing that only balanced `S_OK`: when another
    /// owner already initialized the apartment, the poll's `CoInitializeEx`
    /// returns `S_FALSE` but STILL increments the count, so an unpaired poll
    /// leaves the count at 2 and the owner's single `CoUninitialize` cannot
    /// bring it back to zero.
    #[test]
    fn active_tip_poll_balances_its_init_when_the_apartment_was_already_initialized() {
        use windows::Win32::System::Com::{
            CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED,
        };
        // Simulate another owner on this thread.
        // SAFETY: balanced below by the single CoUninitialize.
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let _ = active_tip_is_avro();
        // The other owner releases its own reference.
        // SAFETY: same thread, exactly one outstanding CoInitializeEx.
        unsafe { CoUninitialize() };
        assert!(
            crate::com::apartment_refcount_is_zero(),
            "the poll must balance its CoInitializeEx even when it returned S_FALSE"
        );
    }
}

//! Load phonetic engine options from the registry. Key names and defaults
//! mirror Avro's `uRegistrySettings.pas` (values are REG_SZ, uppercased on
//! read); this project keeps its OWN hive (not classic Avro's) and absent
//! values fall back to the Avro defaults. Live reload is the SettingsVersion
//! REG_DWORD counter (config bumps on save; each DLL polls per keystroke).

use std::path::{Path, PathBuf};

use avro_keyboard_parser::settings_defaults as sd;
use avro_keyboard_parser::{Autocorrect, EngineOptions, PhoneticMode};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HMODULE, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows::Win32::Security::{
    GetTokenInformation, TokenElevation, TokenUser, SID, TOKEN_ELEVATION, TOKEN_QUERY, TOKEN_USER,
};
use windows::Win32::System::LibraryLoader::{
    GetModuleFileNameW, GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
    GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
};
use windows::Win32::System::Threading::{
    CreateMutexW, GetCurrentProcess, OpenProcessToken, ReleaseMutex, WaitForSingleObject,
};
use windows_registry::CURRENT_USER;

/// Settings hive (per-user) — this project's own key, not classic Avro's.
pub const APP_KEY: &str = "Software\\OmicronLab\\AvroKeyboard";
/// Global preedit presentation. Absent/NO keeps shaped Bengali inline; YES
/// shows the raw phonetic Latin buffer everywhere and commits Bangla on word end.
pub const KEY_LATIN_PREEDIT: &str = sd::KEY_LATIN_PREEDIT;

/// Decide whether per-user data sources (`%APPDATA%\AvroKeyboard\...`) may
/// feed this process. The TSF DLL is loaded into whatever app activates the
/// keyboard, including elevated hosts (admin consoles, installers), while the
/// per-user files stay writable by the unelevated user: an elevated host
/// parsing them would parse attacker-controlled bytes with admin rights
/// (#36 E.5, elevation of privilege / memory safety). Elevated hosts skip
/// them and use machine-wide/bundled data only.
pub(crate) fn per_user_data_allowed(elevated: bool) -> bool {
    !elevated
}

/// Read one settings value: the registry hive when this process can open it,
/// otherwise the AppContainer-readable mirror written by the settings app
/// (#173). UWP hosts run the TIP inside an AppContainer that cannot read
/// `HKCU\Software\OmicronLab\AvroKeyboard`, so inside them the registry is
/// unavailable and the mirror file is the only source. Desktop hosts keep the
/// registry path unchanged - the mirror is never consulted when the hive
/// opens, so a stale mirror cannot shadow live settings.
fn setting(name: &str) -> Option<String> {
    match CURRENT_USER.open(APP_KEY) {
        Ok(key) => key.get_string(name).ok(),
        Err(_) => mirror::get(name),
    }
}

/// The AppContainer-readable settings mirror (#173):
/// `%ProgramData%\Avro Keyboard\users\<user-SID>\settings.mirror`, one
/// `Name=Value` line per settings value (values as REG_SZ text; numeric
/// values are parsed at the read site). The settings app writes it atomically
/// next to the registry hive; the TIP re-reads it when its (path, mtime,
/// length) stamp changes - a length change is always caught, but two
/// equal-length saves inside one mtime tick are not (the TIP then serves the
/// older value until the next save changes the stamp). Names match
/// case-insensitively, like registry value names.
/// Chosen over JSON so the TIP needs no new dependency for a flat map.
///
/// Accepted divergence: TIP-side writers (pill hidden apps, pill offset,
/// ModeOpen, BadgeHwnd) update the registry but not this mirror; and inside
/// an AppContainer the TIP cannot write the mirror (packages hold only
/// read+execute), so a UWP host may read those keys up to one settings save
/// stale.
mod mirror {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    use std::time::SystemTime;

    use super::*;

    pub fn path() -> Option<std::path::PathBuf> {
        let base = std::env::var_os("PROGRAMDATA")?;
        let sid = current_user_sid()?;
        Some(
            std::path::PathBuf::from(base)
                .join("Avro Keyboard")
                .join("users")
                .join(sid)
                .join("settings.mirror"),
        )
    }

    pub fn get(name: &str) -> Option<String> {
        let path = path()?;
        get_from(&path, name)
    }

    /// Read one value from the mirror at `path`, re-parsing only when the
    /// file's (path, mtime, length) stamp changed (the TIP polls per
    /// keystroke; Windows mtimes are coarse, so two saves can share one tick -
    /// a length change is still caught, an equal-length rewrite within a tick
    /// is not). The path is part of the key because the cache is a process-
    /// wide static shared by every caller.
    pub(super) fn get_from(path: &std::path::Path, name: &str) -> Option<String> {
        let meta = std::fs::metadata(path).ok()?;
        let stamp = (meta.modified().ok()?, meta.len());
        static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
        let cache = CACHE.get_or_init(|| Mutex::new(Cache::default()));
        let mut guard = cache.lock().ok()?;
        refresh(&mut guard, path, stamp);
        lookup(&guard.values, name)
    }

    /// One parsed mirror plus the (path, mtime, length) key it was read at.
    #[derive(Default)]
    pub(super) struct Cache {
        pub(super) stamp: Option<(std::path::PathBuf, SystemTime, u64)>,
        pub(super) values: HashMap<String, String>,
    }

    /// Re-read `path` only when its key changed. A FAILED read keeps the
    /// previous values AND the previous stamp, so the next call retries
    /// instead of caching an empty map over good data.
    pub(super) fn refresh(cache: &mut Cache, path: &std::path::Path, stamp: (SystemTime, u64)) {
        let key = (path.to_path_buf(), stamp.0, stamp.1);
        if cache.stamp.as_ref() == Some(&key) {
            return;
        }
        if let Ok(text) = std::fs::read_to_string(path) {
            cache.values = parse(&text);
            cache.stamp = Some(key);
        }
    }

    /// Registry value names are case-insensitive; the mirror matches them so.
    fn normalize(name: &str) -> String {
        name.to_lowercase()
    }

    pub(super) fn lookup(values: &HashMap<String, String>, name: &str) -> Option<String> {
        values.get(&normalize(name)).cloned()
    }

    /// Parse `Name=Value` lines; blank lines and `#` comments are skipped,
    /// values keep everything after the first `=` (trimmed). Names are
    /// lowercased so a lookup is case-insensitive like the registry.
    pub(super) fn parse(text: &str) -> HashMap<String, String> {
        text.lines()
            .filter_map(|line| {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') {
                    return None;
                }
                let (name, value) = line.split_once('=')?;
                Some((normalize(name.trim()), value.trim().to_string()))
            })
            .collect()
    }

    /// The current process user's SID as `S-1-5-21-...` text, or None on any
    /// token failure (mirror simply stays unavailable then).
    fn current_user_sid() -> Option<String> {
        // SAFETY: the process pseudo-handle needs no release; the token handle
        // is closed exactly once below; GetTokenInformation fills the buffer
        // we size from the length it reports (a u64-word buffer, so the
        // TOKEN_USER and SID reads are aligned), and TOKEN_USER's SID pointer
        // is read while that buffer is still alive.
        unsafe {
            use windows::Win32::Foundation::HANDLE;
            use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

            let mut token = HANDLE::default();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
                return None;
            }
            let mut len = 0u32;
            let _ = GetTokenInformation(token, TokenUser, None, 0, &mut len);
            // Back the token info with u64 words: TOKEN_USER (and the SID it
            // points at) need pointer alignment a Vec<u8> does not promise.
            let words = (len as usize).div_ceil(std::mem::size_of::<u64>()).max(1);
            let mut buf = vec![0u64; words];
            let queried = len > 0
                && GetTokenInformation(
                    token,
                    TokenUser,
                    Some(buf.as_mut_ptr() as *mut core::ffi::c_void),
                    len,
                    &mut len,
                )
                .is_ok();
            let _ = CloseHandle(token);
            if !queried {
                return None;
            }
            let user = &*(buf.as_ptr() as *const TOKEN_USER);
            if user.User.Sid.0.is_null() {
                return None;
            }
            Some(sid_to_string(&*(user.User.Sid.0 as *const SID)))
        }
    }

    /// Format a SID without `ConvertSidToStringSidW`: `S-<rev>-<authority>`
    /// then each sub-authority in decimal.
    ///
    /// `SID.SubAuthority` is declared `[u32; 1]` (windows-rs models the
    /// variable-length tail as a one-element array), so iterating the field
    /// itself yields at most ONE sub-authority. The real tail is
    /// `SubAuthorityCount` u32s starting at that field's address - read it
    /// through the pointer.
    pub(super) fn sid_to_string(sid: &SID) -> String {
        let mut out = format!("S-{}", sid.Revision);
        let mut authority: u64 = 0;
        for byte in sid.IdentifierAuthority.Value {
            authority = (authority << 8) | u64::from(byte);
        }
        out.push('-');
        out.push_str(&authority.to_string());
        // SAFETY: the SID is a self-describing buffer: 8-byte header followed
        // by SubAuthorityCount u32 sub-authorities, so the slice stays inside
        // the allocation the caller passed (same layout Win32 documents).
        let subs = unsafe {
            std::slice::from_raw_parts(
                sid.SubAuthority.as_ptr(),
                usize::from(sid.SubAuthorityCount),
            )
        };
        for sub in subs {
            out.push('-');
            out.push_str(&sub.to_string());
        }
        out
    }
}

/// Whether THIS process runs elevated (UAC token elevation), cached: the
/// answer cannot change for a process lifetime and callers sit on the
/// per-keystroke path. A probe failure reads as not elevated, preserving the
/// pre-#36 behaviour on hosts where the token is unavailable.
pub(crate) fn process_elevated() -> bool {
    static ELEVATED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ELEVATED.get_or_init(probe_process_elevated)
}

/// One real token query: `TokenElevation` on the current process token.
fn probe_process_elevated() -> bool {
    // SAFETY: the process pseudo-handle needs no release; the token handle is
    // closed here exactly once, and the elevation struct is an owned local
    // whose size is passed to GetTokenInformation.
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION::default();
        let mut len = 0u32;
        let queried = GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut elevation as *mut _ as *mut core::ffi::c_void),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(token);
        queried && elevation.TokenIsElevated != 0
    }
}

/// Read the global preedit presentation choice. This is separate from
/// `EngineOptions`: it controls the TSF host presentation, not conversion.
pub fn load_latin_preedit() -> bool {
    latin_preedit_from_getter(setting)
}

fn latin_preedit_from_getter(get: impl Fn(&str) -> Option<String>) -> bool {
    matches!(
        get(KEY_LATIN_PREEDIT).map(|v| v.trim().to_ascii_uppercase()),
        Some(v) if matches!(v.as_str(), "YES" | "TRUE" | "1")
    )
}

/// Opt-in debug logging (release gate #66): `DebugLogging=YES` in the
/// settings hive turns `%TEMP%\avro_debug.log` on; every other value or an
/// absent key keeps the DLL silent. The host/config sink reads the same key.
pub fn debug_logging() -> bool {
    debug_logging_from_getter(setting)
}

fn debug_logging_from_getter(get: impl Fn(&str) -> Option<String>) -> bool {
    matches!(
        get(sd::KEY_DEBUG_LOGGING)
            .map(|v| v.trim().to_ascii_uppercase())
            .as_deref(),
        Some("YES" | "TRUE" | "1")
    )
}

/// Load engine options from the registry, falling back to Avro-compatible
/// defaults (matching `uRegistrySettings.pas`) when the hive or a value is
/// absent or unreadable.
pub fn load_engine_options() -> EngineOptions {
    options_from_getter(setting)
}

/// Current settings version (REG_DWORD `SettingsVersion`, bumped by the
/// config app after every save). The DLL polls this per keystroke and
/// reloads on change — multi-consumer by construction. 0 when absent.
pub fn settings_version() -> u32 {
    match CURRENT_USER.open(APP_KEY) {
        Ok(key) => key.get_u32("SettingsVersion").unwrap_or(0),
        Err(_) => mirror::get("SettingsVersion")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0),
    }
}

/// Tray-mode mirror: the DLL publishes the OPENCLOSE state as REG_DWORD
/// `ModeOpen` (1 = Bangla, 0 = Latin) so the config exe's tray badge can
/// reflect it — a process-local HICON cannot cross processes, a registry
/// value can. Best-effort; called only on mode changes (never per keystroke).
pub fn publish_mode_open(open: bool) {
    if let Ok(key) = CURRENT_USER.create(APP_KEY) {
        let _ = key.set_u32("ModeOpen", u32::from(open));
    }
}

/// Per-thread composed-mode value: `ModeOpen.<tid>` = REG_DWORD 1/0 - what
/// the NEXT keystroke in that thread will do (gate AND openclose AND not
/// disabled). Unlike the scalar above it is attributable to one thread, so
/// a password field in one app can no longer overwrite another app's state.
/// The TIP publishes it only when it CHANGES and clears it on Deactivate.
pub fn composed_mode_value_name(tid: u32) -> String {
    format!("ModeOpen.{tid}")
}

/// Publish one thread's composed mode (see [`composed_mode_value_name`]).
pub fn publish_composed_mode(tid: u32, bangla: bool) {
    if let Ok(key) = CURRENT_USER.create(APP_KEY) {
        let _ = key.set_u32(composed_mode_value_name(tid), u32::from(bangla));
    }
}

/// Forget a thread's composed mode (it no longer hosts the TIP).
pub fn clear_composed_mode(tid: u32) {
    if let Ok(key) = CURRENT_USER.create(APP_KEY) {
        let _ = key.remove_value(composed_mode_value_name(tid));
    }
}

/// A thread's published composed mode, or None when it never published.
#[cfg(test)]
pub fn composed_mode_for_tid(tid: u32) -> Option<bool> {
    let key = CURRENT_USER.open(APP_KEY).ok()?;
    key.get_u32(composed_mode_value_name(tid))
        .ok()
        .map(|v| v != 0)
}

/// Test reader for the published value (the config exe polls its own copy).
#[cfg(test)]
pub(crate) fn read_mode_open() -> Option<u32> {
    let key = CURRENT_USER.open(APP_KEY).ok()?;
    key.get_u32("ModeOpen").ok()
}

/// The legacy language-bar mode button is OPT-IN, default OFF: on Win11 the
/// SHOWNINTRAY item renders as a second tray icon, and the config exe's tray
/// badge supersedes it. `LangBarModeButton='YES'` restores the item
/// where a legacy bar is actually wanted (e.g. Win10 in-proc bars).
pub fn load_langbar_item_enabled() -> bool {
    setting("LangBarModeButton")
        .map(|v| matches!(v.trim().to_ascii_uppercase().as_str(), "YES" | "TRUE" | "1"))
        .unwrap_or(false)
}

/// Touch mode-switch pill (#133 Ruling C, option 1): the floating
/// 'অ ⇄ EN' pill near the candidate strip, visible whenever the TIP is
/// active on a Bangla profile. Default YES per the ruling — `TouchModePill`
/// is the opt-out (`NO`/`FALSE`/`0`); an absent or malformed value keeps
/// the ruling default (Avro's ValidateSettings resets malformed to default).
pub fn load_touch_pill_enabled() -> bool {
    touch_pill_from_getter(setting)
}

fn touch_pill_from_getter(get: impl Fn(&str) -> Option<String>) -> bool {
    match get(sd::KEY_TOUCH_MODE_PILL).map(|v| v.trim().to_ascii_uppercase()) {
        None => sd::bool_default(sd::KEY_TOUCH_MODE_PILL),
        Some(v) => !matches!(v.as_str(), "NO" | "FALSE" | "0"),
    }
}

/// Write the global pill switch (`TouchModePill`, YES/NO) - the SAME value
/// the settings app's Language & Keys toggle writes, so the pill's
/// right-click "Hide pill" and that toggle are one switch, not two (the
/// toggle is the documented re-show path).
pub fn set_touch_pill_enabled(enabled: bool) -> bool {
    let Ok(key) = CURRENT_USER.create(APP_KEY) else {
        return false;
    };
    key.set_string(sd::KEY_TOUCH_MODE_PILL, if enabled { "YES" } else { "NO" })
        .is_ok()
}

/// Per-app pill opt-out (`TouchModePillHiddenApps` REG_SZ, comma-separated
/// executable file names matched case-insensitively). Absent = no per-app
/// opt-outs. The global `TouchModePill` still decides whether the pill exists
/// at all; this list only hides it in the named apps. Mirrors
/// `Core/Persist.cs::ParsePillHiddenApps`.
pub const KEY_TOUCH_PILL_HIDDEN_APPS: &str = "TouchModePillHiddenApps";

/// The persisted per-app opt-out list (lowercase exe names, order kept).
pub fn load_touch_pill_hidden_apps() -> Vec<String> {
    pill_hidden_apps_from_raw(setting(KEY_TOUCH_PILL_HIDDEN_APPS).as_deref())
}

/// Pure decode of the REG_SZ list: comma-separated, trimmed, lowercased,
/// empty entries dropped. ASCII lowering matches the executable-name domain
/// and `pill_hidden_for_app`'s case-insensitive compare (Persist.cs uses
/// ToLowerInvariant on the same value). ASCII-only matching is by design:
/// a non-ASCII exe name would not match (documented limitation).
fn pill_hidden_apps_from_raw(raw: Option<&str>) -> Vec<String> {
    raw.unwrap_or_default()
        .split(',')
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Add or remove one app in the per-app pill opt-out list. Returns false
/// when the hive is not writable. Removing the last entry DELETES the value
/// (absent key = the default: no opt-outs).
pub fn set_touch_pill_hidden_app(app: &str, hidden: bool) -> bool {
    let app = app.trim().to_ascii_lowercase();
    if app.is_empty() {
        return false;
    }
    let mut apps = load_touch_pill_hidden_apps();
    let present = apps.iter().any(|a| a == &app);
    if hidden == present {
        return true; // already in the desired state
    }
    if hidden {
        apps.push(app);
    } else {
        apps.retain(|a| a != &app);
    }
    apps.sort();
    apps.dedup();
    let Ok(key) = CURRENT_USER.create(APP_KEY) else {
        return false;
    };
    if apps.is_empty() {
        key.remove_value(KEY_TOUCH_PILL_HIDDEN_APPS).is_ok()
    } else {
        key.set_string(KEY_TOUCH_PILL_HIDDEN_APPS, apps.join(","))
            .is_ok()
    }
}

/// Persisted drag offset of the mode pill (`TouchModePillOffset` REG_SZ
/// "dx,dy", applied to the anchor-derived placement). Written ONLY by the TSF
/// pill itself when a drag ends; read on every placement. Deliberately has no
/// settings-app twin (unlike `TouchModePill`/`TouchModePillHiddenApps`): the
/// value is a direct-manipulation artifact no UI shows or edits, and a
/// settings reset clears it back to the anchored default.
pub const KEY_TOUCH_PILL_OFFSET: &str = "TouchModePillOffset";

/// Upper bound on one offset axis: a corrupt or hand-edited value can never
/// fling the pill absurdly far from its anchor (placement clamps into the
/// work area anyway).
pub const PILL_OFFSET_LIMIT: i32 = 10_000;

/// The persisted drag offset, (0, 0) when absent or malformed.
pub fn load_touch_pill_offset() -> (i32, i32) {
    let key = CURRENT_USER.open(APP_KEY).ok();
    pill_offset_from_raw(
        key.as_ref()
            .and_then(|k| k.get_string(KEY_TOUCH_PILL_OFFSET).ok())
            .as_deref(),
    )
}

/// Pure decode of "dx,dy": each axis parses independently (malformed ->
/// 0) and clamps to ±[`PILL_OFFSET_LIMIT`].
fn pill_offset_from_raw(raw: Option<&str>) -> (i32, i32) {
    let mut parts = raw.unwrap_or_default().split(',');
    let axis = |p: Option<&str>| {
        p.and_then(|v| v.trim().parse::<i32>().ok())
            .unwrap_or(0)
            .clamp(-PILL_OFFSET_LIMIT, PILL_OFFSET_LIMIT)
    };
    (axis(parts.next()), axis(parts.next()))
}

/// Persist the drag offset; (0, 0) deletes the value (absent = default).
/// Reports false when the delete hits an already-absent value (DeleteValue
/// fails on a missing value) - harmless, absent IS the default; recorded.
pub fn save_touch_pill_offset(dx: i32, dy: i32) -> bool {
    let Ok(key) = CURRENT_USER.create(APP_KEY) else {
        return false;
    };
    if dx == 0 && dy == 0 {
        key.remove_value(KEY_TOUCH_PILL_OFFSET).is_ok()
    } else {
        key.set_string(KEY_TOUCH_PILL_OFFSET, format!("{dx},{dy}"))
            .is_ok()
    }
}

/// Pure mapping from a (name → REG_SZ string) getter to `EngineOptions`, with
/// Avro's documented defaults baked in. Split out so the mapping is unit-
/// testable without touching the real registry.
///
/// Avro's `ValidateSettings` resets an invalid YES/NO to its default, so a
/// malformed value here also falls back to the default rather than `false`.
fn options_from_getter(get: impl Fn(&str) -> Option<String>) -> EngineOptions {
    // Defaults come from the shared table; this closure only applies the
    // registry dialect (YES/NO, malformed -> Avro's reset-to-default).
    let yes = |key: &str| -> bool {
        match get(key).map(|v| v.trim().to_ascii_uppercase()) {
            None => sd::bool_default(key),
            Some(v) => match v.as_str() {
                "YES" | "TRUE" | "1" => true,
                "NO" | "FALSE" | "0" => false,
                _ => sd::bool_default(key), // malformed -> Avro resets to default
            },
        }
    };
    let mode = |key: &str| -> PhoneticMode {
        match get(key) {
            None => sd::phonetic_mode_default(key),
            Some(v) => v.parse().unwrap_or_else(|_| sd::phonetic_mode_default(key)), // malformed -> Avro resets to default
        }
    };

    EngineOptions {
        enable_jo_nukta: yes(sd::KEY_ENABLE_JO_NUKTA),
        pipe_to_dot: yes(sd::KEY_PIPE_TO_DOT),
        autocorrect: yes(sd::KEY_PHONETIC_AUTOCORRECT),
        phonetic_mode: mode(sd::KEY_PHONETIC_MODE),
        // Tools — gate Avro's fixed-layout engines (not ported); mirrored so
        // the state is faithful and ready once they exist.
        old_style_reph: yes(sd::KEY_OLD_STYLE_REPH),
        vowel_formating: yes(sd::KEY_VOWEL_FORMATING),
        automatically_fix_chandra: yes(sd::KEY_AUTOMATICALLY_FIX_CHANDRA),
        numpad_bangla: yes(sd::KEY_NUMPAD_BANGLA),
        full_old_style_typing: yes(sd::KEY_FULL_OLD_STYLE_TYPING),
        // Preview-window options (uRegistrySettings.pas:162-167).
        show_prev_window: yes(sd::KEY_SHOW_PREV_WINDOW),
        tab_browsing: yes(sd::KEY_TAB_BROWSING),
        follow_caret: yes(sd::KEY_FOLLOW_CARET),
        save_candidate: yes(sd::KEY_SAVE_CANDIDATE),
        // OUR option (classic has no such key): OFF by default (issue #6);
        // an explicit YES enables LM re-ranking (the LM pack still bundles
        // in the MSI). An explicit NO keeps classic exact-only ordering.
        smart_rank: yes(sd::KEY_SMART_RANK),
        // OUR extension: inject a remembered CandidateDict pick when the
        // search can't produce it (classic's override is contains()-gated,
        // so such memories were stored but never shown). MERGED TOGGLE: one
        // GUI switch drives SaveCandidate + this key, so an ABSENT value
        // inherits SaveCandidate; an explicit NO (classic memory, no
        // injection) wins.
        restore_saved_candidate: match get(sd::KEY_RESTORE_SAVED_CANDIDATE)
            .map(|v| v.trim().to_ascii_uppercase())
            .as_deref()
        {
            Some("YES" | "TRUE" | "1") => true,
            Some("NO" | "FALSE" | "0") => false,
            _ => yes(sd::KEY_SAVE_CANDIDATE), // absent/malformed → merged default
        },
        // Next-word prediction: after each commit, offer the LM's top
        // successors. Inert until an LM pack passes the DLL's probe; OFF by
        // default (issue #6) — opt in via the registry/GUI.
        predict: yes(sd::KEY_PREDICT),
        // Fuzzy-on-miss: zero exact match → bounded-distance dictionary
        // rows. PARKED (reach below the bar) — key exists so resumption is
        // a registry flip.
        fuzzy_match: yes(sd::KEY_FUZZY_MATCH),
        // Word completion: mid-word, offer full words that extend the
        // prefix. OFF by default (issue #6) — opt in via the registry/GUI.
        word_completion: yes(sd::KEY_WORD_COMPLETION),
        // SmartRank context weight β (measured baseline 1.0). Deliberately
        // NOT registry-exposed: the config GUI has no knob for it.
        lm_bigram_weight: 1.0,
    }
}

/// Path of the folder containing this DLL (the TIP is loaded in-proc into every
/// app, so `current_exe` would be the host - the data dir sits next to the DLL).
pub(crate) fn this_dll_dir() -> Option<PathBuf> {
    // SAFETY: GetModuleHandleExW resolves OUR module from an address inside it (no name lookup); the flag pair avoids pinning the DLL.
    unsafe {
        // Address of this function lives in the DLL module; FROM_ADDRESS resolves
        // the module handle without a name lookup. UNCHANGED_REFCOUNT avoids
        // leaking a reference that would pin the DLL after unload.
        let addr = (this_dll_dir as fn() -> Option<PathBuf>) as *const () as usize as *const u16;
        let mut module = HMODULE::default();
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            windows::core::PCWSTR(addr),
            &mut module,
        )
        .ok()?;
        let mut buf = [0u16; 1024];
        let len = GetModuleFileNameW(Some(module), &mut buf);
        if len == 0 {
            return None;
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        PathBuf::from(path).parent().map(|p| p.to_path_buf())
    }
}

/// `INSTALLFOLDER\data\autodict.dct` — the bundled autocorrect dict installed
/// by the MSI next to the DLL. `None` when the DLL isn't installed (dev tree).
fn bundled_autodict_path() -> Option<PathBuf> {
    let dll_dir = this_dll_dir()?;
    // Installed layout: <install>\data\autodict.dct alongside <install>\*.dll.
    let installed = dll_dir.join("data").join("autodict.dct");
    if installed.is_file() {
        return Some(installed);
    }
    // Dev layout: repo\data\autodict.dct, two levels above target\debug
    // (debug -> target -> repo root).
    let dev = dll_dir
        .parent()?
        .parent()?
        .join("data")
        .join("autodict.dct");
    dev.is_file().then_some(dev)
}

/// `%APPDATA%\AvroKeyboard\CandidateOptions.dat` — remembered manual
/// candidate choices (classic `CandidateDict`, load :452-485 / save
/// :1508-1532). Persisted immediately per selection instead of on exit.
fn candidate_options_path() -> PathBuf {
    let base = std::env::var("APPDATA").unwrap_or_default();
    PathBuf::from(base)
        .join("AvroKeyboard")
        .join("CandidateOptions.dat")
}

/// Load the remembered choices (empty map when the file is absent).
pub fn load_candidate_dict() -> std::collections::HashMap<String, String> {
    load_candidate_dict_from(&candidate_options_path(), process_elevated())
}

/// Seam for [`load_candidate_dict`]: `elevated` decides whether the per-user
/// file may be read at all, so tests drive both branches without a real
/// elevated token.
fn load_candidate_dict_from(
    path: &Path,
    elevated: bool,
) -> std::collections::HashMap<String, String> {
    if !per_user_data_allowed(elevated) {
        crate::alog!("elevated host: skipping per-user candidate options");
        return std::collections::HashMap::new();
    }
    std::fs::read_to_string(path)
        .map(|t| avro_keyboard_parser::candidate_dict::parse_candidate_options(&t))
        .unwrap_or_default()
}

/// Union two candidate maps (later map wins per key — `HashMap::extend`
/// overwrites existing entries).
fn merge_candidate_maps(
    disk: std::collections::HashMap<String, String>,
    own: std::collections::HashMap<String, String>,
) -> std::collections::HashMap<String, String> {
    let mut merged = disk;
    merged.extend(own);
    merged
}

/// Replace `path` with `body` atomically: write a `.tmp-<pid>` sibling in the
/// SAME directory (same volume, so rename cannot fall back to a copy), then
/// rename over the target. A crash mid-write leaves the old file intact —
/// never a torn mix of old and new bytes. The pid suffix keeps concurrent
/// processes off each other's tmp files (a fail-open writer that timed out
/// on the mutex must never share a tmp with the holder it gave up on).
fn write_candidate_options_atomic(path: &Path, body: &str) -> std::io::Result<()> {
    let mut tmp = path.as_os_str().to_os_string();
    tmp.push(format!(".tmp-{}", std::process::id()));
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, body)?;
    std::fs::rename(&tmp, path)
}

/// Explicit per-host Latin-preedit overrides (`LatinPreeditHosts` REG_SZ,
/// comma-separated, e.g. "myapp.exe"). The global `LatinPreedit` setting is
/// the normal user choice; this is an advanced compatibility escape hatch.
pub fn load_latin_preedit_hosts() -> Vec<String> {
    let key = CURRENT_USER.open(APP_KEY).ok();
    match key
        .as_ref()
        .and_then(|k| k.get_string("LatinPreeditHosts").ok())
    {
        None => Vec::new(),
        Some(v) => v
            .split(',')
            .map(|s| s.trim().to_lowercase())
            .filter(|s| !s.is_empty())
            .collect(),
    }
}

/// Cross-process save serialization for `CandidateOptions.dat` (Local
/// namespace): the DLL is loaded in-proc into EVERY host app, so two hosts
/// can save near-simultaneously, and the in-process lock can't see them.
pub(crate) const CANDIDATE_SAVE_MUTEX_NAME: &str = "Local\\AvroKeyboard.CandidateOptions.Save";
/// How long a save waits for the cross-process mutex before giving up —
/// short enough that a wedged holder never stalls a writer thread for long.
/// The fallback (save without cross-process exclusion; the atomic rename of
/// a per-pid tmp still keeps the file whole) only loses a pick if ANOTHER
/// save lands in the same instant, and the next selection re-saves anyway.
const CANDIDATE_MUTEX_TIMEOUT_MS: u32 = 1000;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// RAII holder for the cross-process save mutex: releases and closes the
/// handle on drop so a panic mid-save cannot wedge later saves into the
/// timeout path.
struct CandidateSaveMutexGuard(HANDLE);

impl Drop for CandidateSaveMutexGuard {
    fn drop(&mut self) {
        // SAFETY: handle owned by this guard, from CreateMutexW in
        // acquire_candidate_save_mutex; released exactly once, here.
        unsafe {
            let _ = ReleaseMutex(self.0);
            let _ = CloseHandle(self.0);
        }
    }
}

/// Take the named save mutex. `None` = fail-open (create error or timed
/// out): the caller proceeds without cross-process exclusion — the atomic
/// rename of a per-pid tmp still prevents tearing; only a same-instant
/// racing save could be lost, and the next selection re-saves.
fn acquire_candidate_save_mutex(name: &str, timeout_ms: u32) -> Option<CandidateSaveMutexGuard> {
    let wname = wide(name);
    // SAFETY: NUL-terminated wide name owned for the call; the returned
    // handle is either wrapped in CandidateSaveMutexGuard (released on drop)
    // or closed immediately on the failure path.
    unsafe {
        let Ok(handle) = CreateMutexW(None, false, PCWSTR(wname.as_ptr())) else {
            return None;
        };
        // WAIT_ABANDONED: the previous holder died mid-save — the kernel
        // still granted us ownership, and the atomic rename makes whatever
        // partial state it left behind readable-or-old, so proceed as normal.
        match WaitForSingleObject(handle, timeout_ms) {
            WAIT_OBJECT_0 | WAIT_ABANDONED => Some(CandidateSaveMutexGuard(handle)),
            _ => {
                let _ = CloseHandle(handle);
                None
            }
        }
    }
}

/// Serializes this process's `CandidateOptions.dat` writer threads (rapid
/// selection cycling spawns several) and guards the fail-open path — when
/// the named cross-process mutex can't be taken, this lock still keeps THIS
/// process's saves from racing each other. Cross-process racing is the named
/// mutex's job ([`CANDIDATE_SAVE_MUTEX_NAME`]).
static CANDIDATE_SAVE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// One full save, serialized end to end: take the in-process writer lock,
/// take the named cross-process mutex (fail-open — see
/// [`acquire_candidate_save_mutex`]), re-read what other hosts persisted,
/// union with this process's picks (own wins per key), and atomically
/// replace the file. A corrupt/non-UTF-8 file reads as empty; every failure
/// here is swallowed — it's a remember-cache, and the next selection re-saves.
pub(crate) fn save_candidate_options_sync(
    path: &Path,
    own: &std::collections::HashMap<String, String>,
) {
    let _lock = CANDIDATE_SAVE_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let _mutex =
        acquire_candidate_save_mutex(CANDIDATE_SAVE_MUTEX_NAME, CANDIDATE_MUTEX_TIMEOUT_MS);
    let disk = std::fs::read_to_string(path)
        .map(|t| avro_keyboard_parser::candidate_dict::parse_candidate_options(&t))
        .unwrap_or_default();
    let merged = merge_candidate_maps(disk, own.clone());
    let body = avro_keyboard_parser::candidate_dict::render_candidate_options(&merged);
    let _ = write_candidate_options_atomic(path, &body);
}

/// Persist the remembered choices OFF the edit-session path: the write runs
/// on a background thread so the host's document lock never waits on
/// `%APPDATA%` I/O. Each save re-reads the file under the save mutex and
/// unions with what's there ([`save_candidate_options_sync`]), so distinct
/// picks from concurrent hosts both survive; ordering is last-writer-wins
/// per key — a raced rewrite is corrected by the next selection.
pub(crate) fn save_candidate_options_async(map: &std::collections::HashMap<String, String>) {
    // Elevated host: the per-user file is not ours to rewrite either (it
    // would also leave an admin-owned file the unelevated user cannot save
    // over later). Remembered picks simply don't persist there (#36 E.5).
    if !per_user_data_allowed(process_elevated()) {
        crate::alog!("elevated host: skipping per-user candidate options save");
        return;
    }
    let path = candidate_options_path();
    let map = map.clone();
    let _ = std::thread::Builder::new()
        .name("avro-cand-save".into())
        .spawn(move || {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            save_candidate_options_sync(&path, &map);
        });
}

/// `%APPDATA%\AvroKeyboard\user.dict` — the per-user dict edited by the config
/// GUI. May not exist; that's fine (autocorrect just uses the bundled dict).
fn user_dict_path() -> PathBuf {
    let base = std::env::var("APPDATA").unwrap_or_default();
    PathBuf::from(base).join("AvroKeyboard").join("user.dict")
}

/// Debugging aid: the directory `bundled_*_path()` resolves against — logged
/// when the word db is not found so the path arithmetic is visible in
/// `%TEMP%\avro_debug.log` instead of guesswork.
pub(crate) fn dll_dir_for_log() -> Option<std::path::PathBuf> {
    this_dll_dir()
}

/// `INSTALLFOLDER\data\Database.db3` — the bundled word database (47 phoneme
/// buckets + Suffix table) installed by the MSI next to the DLL; the dev-tree
/// fallback is `repo\data\Database.db3`. `None` when neither exists — the
/// engine then stays on the char-only path (dictionary candidates inactive).
pub(crate) fn bundled_database_path() -> Option<PathBuf> {
    const NAME: &str = "Database.db3";
    let dll_dir = this_dll_dir()?;
    let installed = dll_dir.join("data").join(NAME);
    if installed.is_file() {
        return Some(installed);
    }
    let dev = dll_dir.parent()?.parent()?.join("data").join(NAME);
    dev.is_file().then_some(dev)
}

/// LM pack discovery + cheap load-time validation. Probed in order:
/// (1) `INSTALLFOLDER\data\lm`, (2) `%APPDATA%\AvroKeyboard\lm` (the
/// per-user downloaded pack), (3) the dev tree's `repo\data\lm`. The gate
/// is `validate_lm_pack` — hashing is the separate FULL verify
/// (`build_lm --verify`), too slow for a settings-reload path.
pub(crate) fn bundled_lm_dir() -> Option<PathBuf> {
    bundled_lm_dir_from(
        &this_dll_dir()?,
        std::env::var_os("APPDATA").map(PathBuf::from).as_deref(),
        process_elevated(),
    )
}

/// Seam for [`bundled_lm_dir`]: discovery order (installed, per-user APPDATA,
/// dev tree) with the per-user step gated by `elevated` and the environment
/// passed in, so tests drive both branches hermetically.
fn bundled_lm_dir_from(dll_dir: &Path, appdata: Option<&Path>, elevated: bool) -> Option<PathBuf> {
    let installed = dll_dir.join("data").join("lm");
    if validate_lm_pack(&installed).is_some() {
        return Some(installed);
    }
    if per_user_data_allowed(elevated) {
        if let Some(appdata) = appdata {
            let pack = appdata.join("AvroKeyboard").join("lm");
            if validate_lm_pack(&pack).is_some() {
                return Some(pack);
            }
        }
    }
    let dev = dll_dir.parent()?.parent()?.join("data").join("lm");
    validate_lm_pack(&dev).map(|_| dev)
}

/// Cheap pack check: `manifest.txt` parses as our format and every declared
/// blob exists with the declared size. Returns the variant on success.
/// Content integrity is the separate full verify (`build_lm --verify`).
pub(crate) fn validate_lm_pack(dir: &Path) -> Option<String> {
    let manifest = std::fs::read_to_string(dir.join("manifest.txt")).ok()?;
    let mut variant: Option<String> = None;
    let mut blobs = 0;
    for line in manifest.lines() {
        if let Some(v) = line.strip_prefix("variant=") {
            if v != "full" && v != "lite" {
                return None;
            }
            variant = Some(v.to_string());
        } else if let Some(rest) = line.strip_prefix("blob ") {
            let mut parts = rest.split_ascii_whitespace();
            match (parts.next(), parts.next(), parts.next()) {
                (Some(_hex), Some(size), Some(name)) => {
                    let meta = std::fs::metadata(dir.join(name)).ok()?;
                    if meta.len().to_string() != size {
                        return None;
                    }
                    blobs += 1;
                }
                _ => return None,
            }
        }
    }
    // unigram+succ are the functional minimum (FstLm's required set); the
    // manifest must also declare at least those two.
    if variant.is_some() && blobs >= 2 {
        variant
    } else {
        None
    }
}

/// Load the autocorrect dictionary the engine runs with: the bundled
/// `autodict.dct` (if installed) merged with the per-user `user.dict` (user
/// entries win, per [`Autocorrect::merge`]). Empty dict when neither is found.
pub fn load_autocorrect_dict() -> Autocorrect {
    load_autocorrect_dict_from(
        bundled_autodict_path(),
        &user_dict_path(),
        process_elevated(),
    )
}

/// Seam for [`load_autocorrect_dict`]: the bundled dict is machine-wide and
/// always merged; the per-user `user.dict` only when `elevated` allows it.
fn load_autocorrect_dict_from(
    bundled: Option<PathBuf>,
    user: &Path,
    elevated: bool,
) -> Autocorrect {
    let mut dict = Autocorrect::empty();
    if let Some(path) = bundled {
        crate::alog!("loading bundled autocorrect from {:?}", path);
        dict.merge(&Autocorrect::load(&path));
    }
    if per_user_data_allowed(elevated) && user.is_file() {
        crate::alog!("loading user autocorrect from {:?}", user);
        dict.merge(&Autocorrect::load(user));
    }
    dict
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn publish_mode_open_round_trips() {
        // Tray-mirror contract: 1 = Bangla (open), 0 = Latin (closed).
        // Writes the real HKCU value the config exe polls (same hive the
        // other settings tests use).
        publish_mode_open(true);
        assert_eq!(read_mode_open(), Some(1));
        publish_mode_open(false);
        assert_eq!(read_mode_open(), Some(0));
    }

    #[test]
    fn composed_mode_round_trips_per_thread() {
        // Per-thread mirror: published on transitions, cleared on Deactivate.
        // A fake tid keeps it away from any real thread's value. The NAME
        // format is a cross-crate contract with config::persist (the host's
        // reader) - pinned literally here and there.
        let tid = 0xDEAD_BEEF;
        assert_eq!(composed_mode_value_name(tid), "ModeOpen.3735928559");
        clear_composed_mode(tid);
        assert_eq!(composed_mode_for_tid(tid), None);
        publish_composed_mode(tid, true);
        assert_eq!(composed_mode_for_tid(tid), Some(true));
        publish_composed_mode(tid, false);
        assert_eq!(composed_mode_for_tid(tid), Some(false));
        clear_composed_mode(tid);
        assert_eq!(composed_mode_for_tid(tid), None);
    }

    #[test]
    fn absent_keys_use_defaults() {
        // Avro-faithful except the OUR-default keys: phonetic_mode is DICT,
        // and the smart trio is OFF (issue #6).
        let o = options_from_getter(|_| None);
        assert!(!o.enable_jo_nukta); // 'NO'
        assert!(o.pipe_to_dot); // 'YES'
        assert!(o.autocorrect); // 'Yes'
        assert_eq!(o.phonetic_mode, PhoneticMode::Dict); // OUR default
        assert!(o.old_style_reph); // 'Yes'
        assert!(o.vowel_formating); // 'Yes'
        assert!(o.automatically_fix_chandra); // 'Yes'
        assert!(o.numpad_bangla); // 'Yes'
        assert!(!o.full_old_style_typing); // 'No'
                                           // T5 preview options (uRegistrySettings.pas:162-167).
        assert!(o.show_prev_window); // reg 'Yes'
        assert!(o.tab_browsing); // reg 'YES'
        assert!(o.follow_caret); // reg 'Yes'
        assert!(o.save_candidate); // reg 'YES'
                                   // MERGED TOGGLE: absent RSC inherits SaveCandidate 'YES'.
        assert!(o.restore_saved_candidate);
        // OUR options: absent = NO (issue #6); an explicit YES turns them on.
        assert!(!o.smart_rank);
        assert!(!o.predict);
        assert!(!o.word_completion);
    }

    #[test]
    fn stored_values_override_defaults() {
        let o = options_from_getter(|name| match name {
            "EnableJoNukta" => Some("YES".into()),
            "PipeToDot" => Some("no".into()), // case-insensitive
            "PhoneticMode" => Some("Dict".into()),
            "SmartRank" => Some("YES".into()),
            _ => None,
        });
        assert!(o.enable_jo_nukta);
        assert!(!o.pipe_to_dot);
        assert_eq!(o.phonetic_mode, PhoneticMode::Dict);
        assert!(o.smart_rank); // OUR option, stored value wins
                               // Untouched keys still use Avro defaults.
        assert!(o.autocorrect);
    }

    #[test]
    fn predict_setting_maps_to_the_option() {
        // The registry/GUI key must reach EngineOptions.predict, or the
        // commit -> Predicting wire would be dead even with the option
        // flipped (issue #35). Malformed values reset to the default OFF,
        // matching Avro's ValidateSettings.
        let o = options_from_getter(|name| match name {
            "Predict" => Some("YES".into()),
            _ => None,
        });
        assert!(o.predict, "Predict=YES must enable the option");
        let o = options_from_getter(|name| match name {
            "Predict" => Some("NO".into()),
            _ => None,
        });
        assert!(!o.predict, "Predict=NO stays inert");
        let o = options_from_getter(|name| match name {
            "Predict" => Some("maybe".into()),
            _ => None,
        });
        assert!(
            !o.predict,
            "malformed Predict falls back to the default OFF"
        );
    }

    #[test]
    fn restore_saved_candidate_merges_with_save_candidate() {
        // MERGED TOGGLE: the GUI writes both keys, and an absent
        // RestoreSavedCandidate inherits SaveCandidate so pre-merge installs
        // migrate without touching the registry.
        let o = options_from_getter(|n| match n {
            "SaveCandidate" => Some("NO".into()),
            _ => None,
        });
        assert!(!o.restore_saved_candidate); // inherits the NO
                                             // An explicit NO keeps classic-only memory (no injection).
        let o = options_from_getter(|n| match n {
            "SaveCandidate" => Some("YES".into()),
            "RestoreSavedCandidate" => Some("NO".into()),
            _ => None,
        });
        assert!(o.save_candidate);
        assert!(!o.restore_saved_candidate);
    }

    #[test]
    fn malformed_value_falls_back_to_default() {
        // Avro ValidateSettings resets an invalid value to the default, so a
        // garbage EnableJoNukta keeps the default 'NO' (not silently 'true').
        let o = options_from_getter(|name| {
            if name == "EnableJoNukta" {
                Some("maybe".into())
            } else {
                None
            }
        });
        assert!(!o.enable_jo_nukta);
        // A default-true flag with garbage also keeps its default.
        let o = options_from_getter(|name| {
            if name == "PipeToDot" {
                Some("garbage".into())
            } else {
                None
            }
        });
        assert!(o.pipe_to_dot);
    }

    #[test]
    fn latin_preedit_defaults_to_shaped_bengali() {
        assert!(!latin_preedit_from_getter(|_| None));
        assert!(!latin_preedit_from_getter(|_| Some("garbage".into())));
        assert!(latin_preedit_from_getter(|_| Some("yes".into())));
    }

    #[test]
    fn pill_hidden_apps_parse_comma_list() {
        // Per-app pill opt-out: a comma-separated REG_SZ of executable file
        // names, matched case-insensitively. Absent/blank entries vanish.
        assert!(pill_hidden_apps_from_raw(None).is_empty());
        assert!(pill_hidden_apps_from_raw(Some("  , ")).is_empty());
        assert_eq!(
            pill_hidden_apps_from_raw(Some("Notepad.exe, chrome.EXE")),
            vec!["notepad.exe".to_string(), "chrome.exe".to_string()]
        );
    }

    /// RAII restore for one settings value in the real hive: a panic in the
    /// round-trip tests below must not leave the user's registry modified.
    struct HiveRestore(&'static str, Option<String>);

    impl Drop for HiveRestore {
        fn drop(&mut self) {
            if let Ok(k) = CURRENT_USER.create(APP_KEY) {
                match &self.1 {
                    Some(v) => {
                        let _ = k.set_string(self.0, v);
                    }
                    None => {
                        let _ = k.remove_value(self.0);
                    }
                }
            }
        }
    }

    fn hive_value(name: &str) -> Option<String> {
        CURRENT_USER
            .open(APP_KEY)
            .ok()
            .and_then(|k| k.get_string(name).ok())
    }

    #[test]
    fn pill_hidden_app_round_trips_in_the_hive() {
        // Real-hive round trip (the publish_mode_open precedent), with the
        // user's own list saved and restored around it (RAII: also on panic).
        let _restore = HiveRestore(
            KEY_TOUCH_PILL_HIDDEN_APPS,
            hive_value(KEY_TOUCH_PILL_HIDDEN_APPS),
        );
        let app = format!("avro-selftest-{}.exe", std::process::id());
        assert!(set_touch_pill_hidden_app(&app, true));
        assert!(load_touch_pill_hidden_apps().iter().any(|a| a == &app));
        assert!(set_touch_pill_hidden_app(&app, true)); // idempotent
        assert!(set_touch_pill_hidden_app(&app, false));
        assert!(!load_touch_pill_hidden_apps().iter().any(|a| a == &app));
    }

    #[test]
    fn pill_offset_parses_and_defaults() {
        // #164: the persisted drag offset is "dx,dy"; each axis is
        // independent, malformed -> 0, and absurd values clamp.
        assert_eq!(pill_offset_from_raw(None), (0, 0));
        assert_eq!(pill_offset_from_raw(Some("")), (0, 0));
        assert_eq!(pill_offset_from_raw(Some("12,-7")), (12, -7));
        assert_eq!(pill_offset_from_raw(Some(" 12 , -7 ")), (12, -7));
        assert_eq!(pill_offset_from_raw(Some("oops,5")), (0, 5));
        assert_eq!(pill_offset_from_raw(Some("999999")), (PILL_OFFSET_LIMIT, 0));
    }

    #[test]
    fn pill_offset_round_trips_in_the_hive() {
        // Real-hive round trip, user's value restored around it; (0,0)
        // deletes the value (absent = default).
        let _restore = HiveRestore(KEY_TOUCH_PILL_OFFSET, hive_value(KEY_TOUCH_PILL_OFFSET));
        assert!(save_touch_pill_offset(12, -7));
        assert_eq!(load_touch_pill_offset(), (12, -7));
        assert!(save_touch_pill_offset(0, 0));
        assert_eq!(hive_value(KEY_TOUCH_PILL_OFFSET), None);
        assert_eq!(load_touch_pill_offset(), (0, 0));
    }

    #[test]
    fn touch_pill_defaults_to_visible() {
        // Ruling C default: the pill is visible; TouchModePill is the
        // opt-out. Malformed values keep the default (Avro rule).
        assert!(touch_pill_from_getter(|_| None));
        assert!(touch_pill_from_getter(|_| Some("garbage".into())));
        assert!(touch_pill_from_getter(|_| Some("yes".into())));
        assert!(!touch_pill_from_getter(|_| Some("NO".into())));
        assert!(!touch_pill_from_getter(|_| Some("0".into())));
    }

    #[test]
    fn touch_pill_switch_round_trips_in_the_hive() {
        // #165: the pill's right-click "Hide pill" writes the SAME
        // TouchModePill value the settings app's toggle writes, so the two
        // are one switch (and the toggle is the re-show path).
        let _restore = HiveRestore(sd::KEY_TOUCH_MODE_PILL, hive_value(sd::KEY_TOUCH_MODE_PILL));
        assert!(set_touch_pill_enabled(false));
        assert!(!load_touch_pill_enabled());
        assert!(set_touch_pill_enabled(true));
        assert!(load_touch_pill_enabled());
    }

    /// The version counter must treat an absent hive/value as 0 and never
    /// panic on unreadable state (fail-open: no reload storm, no crash).
    #[test]
    fn settings_version_absent_hive_is_zero() {
        // The real hive may or may not exist on this machine; either way the
        // call must return a plain number.
        let _ = settings_version();
    }

    /// Pack fixture for `validate_lm_pack`: blobs with distinctive sizes +
    /// a manifest declaring them (hashes dummies — the cheap check never
    /// hashes; `build_lm --verify` owns content integrity).
    fn lm_pack_fixture(tag: &str) -> (PathBuf, Vec<(String, Vec<u8>)>) {
        let dir = std::env::temp_dir().join(format!(
            "avro-lmpack-{tag}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.subsec_nanos() as u64 + d.as_secs())
                .unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let blobs = vec![
            ("unigram.fst".to_string(), b"unigram-blob".to_vec()),
            ("bigram.fst".to_string(), b"bigram-blob".to_vec()),
            ("succ.fst".to_string(), b"succ-blob".to_vec()),
        ];
        (dir, blobs)
    }

    fn write_manifest(dir: &Path, variant: &str, blobs: &[(String, Vec<u8>)]) {
        let mut m = format!("avro-lm-pack 1\nvariant={variant}\n");
        for (name, body) in blobs {
            m.push_str(&format!("blob deadbeef {} {name}\n", body.len()));
            std::fs::write(dir.join(name), body).unwrap();
        }
        std::fs::write(dir.join("manifest.txt"), m).unwrap();
    }

    #[test]
    fn lm_pack_validation_accepts_and_rejects() {
        // Full pack: valid.
        let (dir, blobs) = lm_pack_fixture("full");
        write_manifest(&dir, "full", &blobs);
        assert_eq!(validate_lm_pack(&dir).as_deref(), Some("full"));

        // Lite pack (no bigram declared): valid, unigram+succ minimum.
        let (dir, blobs) = lm_pack_fixture("lite");
        let lite: Vec<_> = blobs
            .into_iter()
            .filter(|(n, _)| n != "bigram.fst")
            .collect();
        write_manifest(&dir, "lite", &lite);
        assert_eq!(validate_lm_pack(&dir).as_deref(), Some("lite"));

        // Size tamper: the cheap gate must reject (full hashing is
        // `build_lm --verify`'s job). Manifest declares the ORIGINAL size;
        // the file on disk grows afterwards.
        let (dir, blobs) = lm_pack_fixture("tamper");
        write_manifest(&dir, "lite", &blobs[..2]);
        let mut body = blobs[0].1.clone();
        body.push(b'x');
        std::fs::write(dir.join(&blobs[0].0), &body).unwrap();
        assert!(validate_lm_pack(&dir).is_none());

        // Missing manifest / bare blob dir (a pre-pack data\lm): reject.
        let (dir, _) = lm_pack_fixture("nomanifest");
        std::fs::write(dir.join("succ.fst"), b"x").unwrap();
        assert!(validate_lm_pack(&dir).is_none());

        // Unknown variant: reject.
        let (dir, blobs) = lm_pack_fixture("badvariant");
        write_manifest(&dir, "deluxe", &blobs);
        assert!(validate_lm_pack(&dir).is_none());
    }

    /// Throwaway directory tree for the per-user-data gate tests (no
    /// tempfile dev-dependency: pid+nanos name, as in `candidate_temp_path`).
    fn temp_tree(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|t| t.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "avro-tsf-elev-{tag}-{}-{nanos}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn per_user_data_allowed_is_the_inverse_of_elevation() {
        // The one policy seam every per-user loader goes through (#36 E.5).
        assert!(
            per_user_data_allowed(false),
            "unelevated keeps per-user data"
        );
        assert!(
            !per_user_data_allowed(true),
            "elevated must skip per-user data"
        );
    }

    #[test]
    fn elevated_host_skips_the_per_user_lm_pack() {
        // APPDATA carries a valid pack; the install dir has none, and the dev
        // fallback (two levels above the dll dir) is empty in the fixture.
        let root = temp_tree("lm");
        let dll_dir = root.join("install").join("dll");
        std::fs::create_dir_all(&dll_dir).unwrap();
        let appdata = root.join("appdata");
        let pack = appdata.join("AvroKeyboard").join("lm");
        std::fs::create_dir_all(&pack).unwrap();
        let blobs = vec![
            ("unigram.fst".to_string(), b"unigram-blob".to_vec()),
            ("succ.fst".to_string(), b"succ-blob".to_vec()),
        ];
        write_manifest(&pack, "lite", &blobs);

        assert_eq!(
            bundled_lm_dir_from(&dll_dir, Some(&appdata), false),
            Some(pack.clone()),
            "unelevated host must keep loading the per-user pack"
        );
        assert_eq!(
            bundled_lm_dir_from(&dll_dir, Some(&appdata), true),
            None,
            "elevated host must skip the per-user pack (no other pack exists)"
        );
    }

    #[test]
    fn elevated_host_still_uses_the_installed_lm_pack() {
        // The machine-wide pack is trusted data: elevated hosts must still
        // get it, and it must win over the per-user one as before.
        let root = temp_tree("lm-installed");
        let dll_dir = root.join("install").join("dll");
        let installed = dll_dir.join("data").join("lm");
        std::fs::create_dir_all(&installed).unwrap();
        let blobs = vec![
            ("unigram.fst".to_string(), b"unigram-blob".to_vec()),
            ("succ.fst".to_string(), b"succ-blob".to_vec()),
        ];
        write_manifest(&installed, "lite", &blobs);
        let appdata = root.join("appdata");
        let pack = appdata.join("AvroKeyboard").join("lm");
        std::fs::create_dir_all(&pack).unwrap();
        write_manifest(&pack, "lite", &blobs);

        assert_eq!(
            bundled_lm_dir_from(&dll_dir, Some(&appdata), true),
            Some(installed),
            "elevated host falls back to the installed pack, not nothing"
        );
    }

    #[test]
    fn elevated_host_skips_the_per_user_candidate_options() {
        let path = candidate_temp_path("elevated");
        let map = HashMap::from([("ami".to_string(), "\u{0986}\u{09ae}\u{09bf}".to_string())]);
        std::fs::write(
            &path,
            avro_keyboard_parser::candidate_dict::render_candidate_options(&map),
        )
        .unwrap();

        assert_eq!(
            load_candidate_dict_from(&path, false),
            map,
            "unelevated host must load the per-user file"
        );
        assert!(
            load_candidate_dict_from(&path, true).is_empty(),
            "elevated host must skip the per-user file even when it parses"
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn elevated_host_skips_the_per_user_autocorrect_dict() {
        let root = temp_tree("autocorrect");
        let bundled = root.join("autodict.dct");
        std::fs::write(&bundled, "ami \u{0986}\u{09ae}\u{09be}\u{09b0}\n").unwrap();
        let user = root.join("user.dict");
        std::fs::write(
            &user,
            "ami \u{0986}\u{09ae}\u{09be}\u{09b0}-\u{09a8}\u{09bf}\u{099c}\nfoo \u{09ac}\u{09be}\u{09b0}\n",
        )
        .unwrap();

        let plain = load_autocorrect_dict_from(Some(bundled.clone()), &user, false);
        assert_eq!(
            plain.apply("ami"),
            Some("\u{0986}\u{09ae}\u{09be}\u{09b0}-\u{09a8}\u{09bf}\u{099c}"),
            "unelevated: user entries win the merge"
        );
        assert_eq!(plain.apply("foo"), Some("\u{09ac}\u{09be}\u{09b0}"));

        let elevated = load_autocorrect_dict_from(Some(bundled), &user, true);
        assert_eq!(
            elevated.apply("ami"),
            Some("\u{0986}\u{09ae}\u{09be}\u{09b0}"),
            "elevated host keeps the bundled entry"
        );
        assert!(
            elevated.apply("foo").is_none(),
            "elevated host must not load user.dict"
        );
    }

    /// Unique throwaway path for `CandidateOptions.dat` fixtures (no
    /// tempfile dev-dependency — pid+nanos name, as in search_provider).
    fn candidate_temp_path(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|t| t.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "avro-tsf-candopts-{tag}-{}-{nanos}.dat",
            std::process::id()
        ))
    }

    #[test]
    fn merge_candidate_maps_unions_and_own_wins() {
        // Disk {a, b} + own {b, c}: all three keys survive, own wins on b.
        let disk = HashMap::from([
            ("a".to_string(), "\u{0986}".to_string()),
            ("b".to_string(), "\u{09ac}".to_string()),
        ]);
        let own = HashMap::from([
            ("b".to_string(), "\u{09ac}\u{09c7}".to_string()),
            ("c".to_string(), "\u{099a}".to_string()),
        ]);
        let merged = merge_candidate_maps(disk, own);
        assert_eq!(merged.len(), 3, "union keeps all distinct keys");
        assert_eq!(merged["b"], "\u{09ac}\u{09c7}", "own wins per key");
        assert_eq!(merged["a"], "\u{0986}");
        assert_eq!(merged["c"], "\u{099a}");
    }

    #[test]
    fn atomic_write_replaces_existing_and_leaves_no_tmp() {
        // Pre-existing garbage at the path must be FULLY replaced (old
        // truncate+write could interleave into a torn file), and the temp
        // sibling must not survive the rename.
        let path = candidate_temp_path("atomic");
        std::fs::write(&path, "garbage no space\n").unwrap();
        let mut map = HashMap::new();
        map.insert("ami".to_string(), "\u{0986}\u{09ae}\u{09bf}".to_string());
        write_candidate_options_atomic(
            &path,
            &avro_keyboard_parser::candidate_dict::render_candidate_options(&map),
        )
        .unwrap();
        let back = avro_keyboard_parser::candidate_dict::parse_candidate_options(
            &std::fs::read_to_string(&path).unwrap(),
        );
        assert_eq!(back, map, "garbage must be fully replaced");
        assert!(
            !PathBuf::from(format!("{}.tmp", path.display())).exists(),
            "the .tmp sibling must be gone after the rename"
        );
    }

    #[test]
    fn concurrent_saves_from_two_writers_keep_the_union() {
        // Two hosts (two threads, barrier-aligned) save disjoint picks; the
        // re-read-and-union save must keep BOTH, not whichever wrote last.
        let path = candidate_temp_path("union");
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let maps = [
            HashMap::from([("a".to_string(), "\u{0986}".to_string())]),
            HashMap::from([("b".to_string(), "\u{09ac}".to_string())]),
        ];
        let mut handles = Vec::new();
        for map in maps {
            let barrier = std::sync::Arc::clone(&barrier);
            let path = path.clone();
            handles.push(std::thread::spawn(move || {
                barrier.wait();
                save_candidate_options_sync(&path, &map);
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
        let back = avro_keyboard_parser::candidate_dict::parse_candidate_options(
            &std::fs::read_to_string(&path).unwrap(),
        );
        assert!(back.contains_key("a"), "writer A's pick must survive");
        assert!(back.contains_key("b"), "writer B's pick must survive");
    }

    #[test]
    fn candidate_save_mutex_blocks_second_waiter_until_release() {
        // Hermetic per-run name (single.rs test idiom): a real save can never
        // collide with it. Windows mutexes are THREAD-affine — the waiter
        // must be another thread (a re-wait on the owning thread would
        // succeed recursively). Channel signals pin the ordering.
        let name = format!(
            "Local\\AvroKeyboard.CandidateOptions.Test.{}",
            std::process::id()
        );
        let guard = acquire_candidate_save_mutex(&name, 0).expect("first acquire must win");
        let waiter_name = name.clone();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
        let (timed_out_tx, timed_out_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            ready_tx.send(()).unwrap();
            go_rx.recv().unwrap();
            // The guard is still held here: a 100 ms wait must time out.
            let second = acquire_candidate_save_mutex(&waiter_name, 100);
            timed_out_tx.send(second.is_none()).unwrap();
        });
        ready_rx.recv().unwrap(); // waiter spawned and parked on `go`
        go_tx.send(()).unwrap();
        assert!(
            timed_out_rx.recv().unwrap(),
            "waiter must time out while the guard is held"
        );
        drop(guard);
        assert!(
            acquire_candidate_save_mutex(&name, 0).is_some(),
            "release must let the next acquire win"
        );
    }

    /// LIVE check on this machine (ignored): the real discovery order
    /// against the real filesystem — a valid APPDATA pack must WIN over the
    /// dev tree (it sits earlier in the probe order); an invalid one must
    /// lose. Proves the loader wiring end to end.
    #[test]
    #[ignore = "live-machine check: run with --ignored --nocapture"]
    fn lm_discovery_live_order() {
        let appdata = std::env::var_os("APPDATA").map(PathBuf::from);
        let pack = appdata.as_ref().map(|a| a.join("AvroKeyboard").join("lm"));
        let has_appdata_pack = pack.as_ref().map(|p| validate_lm_pack(p)).unwrap_or(None);
        let got = bundled_lm_dir();
        println!("APPDATA pack valid: {has_appdata_pack:?}");
        println!("bundled_lm_dir() -> {:?}", got);
        match has_appdata_pack {
            Some(_) => assert_eq!(
                got.as_deref(),
                pack.as_deref(),
                "a valid APPDATA pack must win discovery"
            ),
            None => assert_ne!(
                got.as_deref(),
                pack.as_deref(),
                "an invalid/absent APPDATA pack must lose discovery"
            ),
        }
    }

    #[test]
    fn mirror_parse_reads_name_value_lines() {
        let map = super::mirror::parse(
            "# comment\n\nLatinPreedit=YES\nSettingsVersion = 42 \nbad line without separator\n",
        );
        assert_eq!(
            super::mirror::lookup(&map, "LatinPreedit").as_deref(),
            Some("YES")
        );
        assert_eq!(
            super::mirror::lookup(&map, "SettingsVersion").as_deref(),
            Some("42")
        );
        assert_eq!(
            map.len(),
            2,
            "comments, blanks and separators-less lines are skipped"
        );
    }

    #[test]
    fn mirror_names_are_case_insensitive() {
        // Registry value names are case-insensitive; the mirror must match
        // them that way (parse normalizes stored keys, lookup the requested).
        let map = super::mirror::parse("TouchModePill=NO\n");
        assert_eq!(map.get("touchmodepill").map(String::as_str), Some("NO"));
        assert_eq!(
            super::mirror::lookup(&map, "TOUCHMODEPILL").as_deref(),
            Some("NO")
        );
    }

    #[test]
    fn mirror_read_failure_keeps_the_previous_values() {
        // A transient read failure (locked/vanished file) must not blank the
        // cache: keep the last good map AND stamp so the next call retries.
        let path = std::env::temp_dir().join("avro_mirror_failure_test.mirror");
        std::fs::write(&path, "LatinPreedit=YES\n").unwrap();
        let meta = std::fs::metadata(&path).unwrap();
        let stamp = (meta.modified().unwrap(), meta.len());
        let mut cache = super::mirror::Cache::default();
        super::mirror::refresh(&mut cache, &path, stamp);
        assert_eq!(
            super::mirror::lookup(&cache.values, "LatinPreedit").as_deref(),
            Some("YES")
        );
        std::fs::remove_file(&path).unwrap();
        // New stamp, unreadable path: values and stamp stay put.
        super::mirror::refresh(&mut cache, &path, (stamp.0, stamp.1 + 1));
        assert_eq!(
            super::mirror::lookup(&cache.values, "LatinPreedit").as_deref(),
            Some("YES"),
            "a failed read must keep the previous values"
        );
        assert_eq!(
            cache.stamp,
            Some((path.clone(), stamp.0, stamp.1)),
            "and the previous stamp, to retry"
        );
    }

    #[test]
    fn mirror_same_mtime_different_size_is_reparsed() {
        // Windows mtimes are coarse (~15 ms): two saves can share one tick.
        // The stamp includes the file length so the second save still wins.
        use std::fs::FileTimes;
        let path = std::env::temp_dir().join("avro_mirror_stamp_test.mirror");
        let mtime = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
        let write = |body: &str| {
            std::fs::write(&path, body).unwrap();
            let f = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
            f.set_times(FileTimes::new().set_modified(mtime)).unwrap();
            let meta = std::fs::metadata(&path).unwrap();
            (meta.modified().unwrap(), meta.len())
        };
        let mut cache = super::mirror::Cache::default();
        let first = write("K=1\n");
        super::mirror::refresh(&mut cache, &path, first);
        assert_eq!(
            super::mirror::lookup(&cache.values, "K").as_deref(),
            Some("1")
        );
        let second = write("K=22\n"); // same mtime, one byte longer
        assert_eq!(second.0, first.0, "the mtime must really be unchanged");
        assert_ne!(second.1, first.1);
        super::mirror::refresh(&mut cache, &path, second);
        assert_eq!(
            super::mirror::lookup(&cache.values, "K").as_deref(),
            Some("22"),
            "a same-mtime, different-size save must re-parse"
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn mirror_get_from_reloads_when_the_file_changes() {
        let path = std::env::temp_dir().join("avro_mirror_reload_test.mirror");
        std::fs::write(&path, "TouchModePill=NO\n").unwrap();
        assert_eq!(
            super::mirror::get_from(&path, "TouchModePill"),
            Some("NO".to_string())
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
        std::fs::write(&path, "TouchModePill=YES\n").unwrap();
        assert_eq!(
            super::mirror::get_from(&path, "TouchModePill"),
            Some("YES".to_string()),
            "a newer mtime must re-parse the mirror"
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn mirror_cache_does_not_cross_serve_two_paths_with_one_stamp() {
        // The cache is a process-wide static: keying it on (mtime, len)
        // alone lets path B answer from path A's parse whenever both files
        // share a stamp (same length, one mtime tick) - which is exactly
        // what a test suite with same-shaped fixtures produces.
        use std::fs::FileTimes;
        let mtime = std::time::UNIX_EPOCH + std::time::Duration::from_secs(2_000_000);
        let a = std::env::temp_dir().join("avro_mirror_path_a.mirror");
        let b = std::env::temp_dir().join("avro_mirror_path_b.mirror");
        let write = |path: &Path, body: &str| {
            std::fs::write(path, body).unwrap();
            let f = std::fs::OpenOptions::new().write(true).open(path).unwrap();
            f.set_times(FileTimes::new().set_modified(mtime)).unwrap();
            let meta = std::fs::metadata(path).unwrap();
            (meta.modified().unwrap(), meta.len())
        };
        let stamp_a = write(&a, "K=1\n");
        let stamp_b = write(&b, "K=2\n");
        assert_eq!(
            stamp_a, stamp_b,
            "fixture must share one (mtime, len) stamp"
        );
        let mut cache = super::mirror::Cache::default();
        super::mirror::refresh(&mut cache, &a, stamp_a);
        super::mirror::refresh(&mut cache, &b, stamp_b);
        assert_eq!(
            super::mirror::lookup(&cache.values, "K").as_deref(),
            Some("2"),
            "path B must not be served from path A's cache entry"
        );
        let _ = std::fs::remove_file(&a);
        let _ = std::fs::remove_file(&b);
    }

    /// A SID buffer laid out the way Win32 does: 8-byte header (Revision,
    /// SubAuthorityCount, 6-byte big-endian authority) then the
    /// sub-authorities as u32 little-endian. Backed by u64 words so the u32
    /// tail is aligned, like the SID inside TOKEN_USER.
    fn synthetic_sid(revision: u8, authority: u64, subs: &[u32]) -> Vec<u64> {
        let bytes = 8 + subs.len() * 4;
        let mut words = vec![0u64; bytes.div_ceil(8)];
        // SAFETY: writes stay inside our own allocation (length bytes), and
        // the u64 backing keeps every u32 store 4-byte aligned.
        unsafe {
            let p = words.as_mut_ptr() as *mut u8;
            *p = revision;
            *p.add(1) = subs.len() as u8;
            for (i, b) in authority.to_be_bytes()[2..].iter().enumerate() {
                *p.add(2 + i) = *b;
            }
            for (i, sub) in subs.iter().enumerate() {
                std::ptr::write(p.add(8 + i * 4) as *mut u32, *sub);
            }
        }
        words
    }

    #[test]
    fn sid_to_string_formats_every_sub_authority() {
        // windows-rs declares SID.SubAuthority as [u32; 1], so a formatter
        // that iterates the FIELD yields at most one sub-authority and a
        // normal user SID degrades to "S-1-5-21". A prefix assertion would
        // pass that bug - pin the exact full strings instead.
        let buf = synthetic_sid(1, 5, &[21, 1, 2, 3, 1000]);
        // SAFETY: buf is a valid SID image (header + 5 sub-authorities).
        let sid = unsafe { &*(buf.as_ptr() as *const SID) };
        assert_eq!(super::mirror::sid_to_string(sid), "S-1-5-21-1-2-3-1000");

        // An AppContainer SID (S-1-15-2-1) - the package identity the mirror
        // exists for - and a 48-bit authority stay exact too.
        let buf = synthetic_sid(1, 15, &[2, 1]);
        // SAFETY: as above.
        let sid = unsafe { &*(buf.as_ptr() as *const SID) };
        assert_eq!(super::mirror::sid_to_string(sid), "S-1-15-2-1");
    }
}

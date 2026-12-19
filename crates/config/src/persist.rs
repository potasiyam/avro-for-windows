//! Engine settings persistence — the WRITE-side twin of
//! `crates/tsf/src/settings.rs` (the DLL's reader): key names, value encoding
//! (REG_SZ "YES"/"NO"), and Avro `uRegistrySettings.pas` defaults must match
//! exactly. Hive: `HKCU\Software\OmicronLab\AvroKeyboard` (per-user).

use avro_keyboard_parser::{EngineOptions, PhoneticMode};
use windows_registry::{Key, CURRENT_USER};

/// A settings-persistence failure. The public savers in this module return
/// `Result<(), StorageError>` instead of a bare `bool` so a write failure can
/// carry the underlying cause instead of being silently collapsed. The
/// registry dialect (key names, `YES`/`NO` encoding, defaults) is unchanged —
/// only the return type moves (issue #104, ruling item 2 / #79 candidate 4).
#[derive(Debug)]
pub enum StorageError {
    /// A registry key create/set failed.
    Registry(windows::core::Error),
    /// A local path/exe query needed for the write failed.
    Io(std::io::Error),
}

impl std::fmt::Display for StorageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StorageError::Registry(e) => write!(f, "registry write failed: {e}"),
            StorageError::Io(e) => write!(f, "settings path error: {e}"),
        }
    }
}

impl std::error::Error for StorageError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            StorageError::Registry(e) => Some(e),
            StorageError::Io(e) => Some(e),
        }
    }
}

impl From<windows::core::Error> for StorageError {
    fn from(e: windows::core::Error) -> Self {
        StorageError::Registry(e)
    }
}

impl From<std::io::Error> for StorageError {
    fn from(e: std::io::Error) -> Self {
        StorageError::Io(e)
    }
}

/// Fold one write into the first-error slot. Multi-value savers attempt every
/// value even when an earlier one failed (the old `ok &= ...` behavior), then
/// report the first failure — behavior-neutral with the former bool version.
fn record_write(result: Result<(), windows::core::Error>, first: &mut Option<StorageError>) {
    if let Err(e) = result {
        if first.is_none() {
            *first = Some(StorageError::Registry(e));
        }
    }
}

/// Settings hive (per-user); must equal `crates/tsf/src/settings.rs`.
pub const APP_KEY: &str = "Software\\OmicronLab\\AvroKeyboard";
/// Global preedit presentation. NO (default) keeps shaped Bengali inline;
/// YES shows raw phonetic Latin in every host until commit.
pub const KEY_LATIN_PREEDIT: &str = "LatinPreedit";

/// Mode-switch hotkey virtual key (REG_SZ hex, e.g. "0x7B"), registered by
/// the config exe as a system-wide `RegisterHotKey` (§system-hotkey).
/// Falls back to `DEFAULT_MODE_SWITCH_VK`/`DEFAULT_MODE_SWITCH_MODS`.
pub const KEY_MODE_SWITCH_VK: &str = "ModeSwitchVk";
/// Mode-switch hotkey modifier bitmask (REG_SZ decimal, TF_MOD_*). "0" = none.
pub const KEY_MODE_SWITCH_MODS: &str = "ModeSwitchMods";
/// Default mode-switch hotkey virtual key (F12 = VK_F12).
pub const DEFAULT_MODE_SWITCH_VK: &str = "0x7B";
/// Default mode-switch hotkey modifier bitmask (TF_MOD_*/MOD_* share bit
/// values; 2 = Ctrl). Default Ctrl+F12 — bare F12 is externally owned on
/// real machines, and Alt-family VKs never arrive as a usable trigger.
pub const DEFAULT_MODE_SWITCH_MODS: &str = "2";

/// Settings-window UI language (REG_SZ "en"/"bn"; `lang.rs`). English when
/// absent — the default UI.
pub const KEY_UI_LANG: &str = "UiLang";

/// "Show touch-keyboard state in the tray" (REG_SZ YES/NO; issue #188).
/// Default NO; the host re-reads it every time the tray menu opens, so a
/// flip applies live without a `SettingsVersion` bump.
pub const KEY_TOUCH_KEYBOARD_AWARE: &str = "TouchKeyboardAware";

/// Update-checker state (issue #135), REG_DWORD under APP_KEY.
/// `CheckUpdatesEnabled` defaults to 1 when absent; `LastUpdateCheck` is a
/// Unix-seconds timestamp; `UpdateFailures` is the consecutive-failure count
/// that drives the 1 h -> 6 h -> 24 h backoff. A `reset_all()` wipes these
/// with the rest of the subtree, which restores the defaults honestly.
pub const KEY_CHECK_UPDATES_ENABLED: &str = "CheckUpdatesEnabled";
pub const KEY_LAST_UPDATE_CHECK: &str = "LastUpdateCheck";
pub const KEY_UPDATE_FAILURES: &str = "UpdateFailures";

/// Pure decode of the persisted `CheckUpdatesEnabled` DWORD: `0` disables
/// automatic checks; any other value, including absent, means enabled. The
/// WinUI Core `UpdateState.EnabledFromValue` is the C# twin of this rule.
pub fn update_check_enabled(dword: Option<u32>) -> bool {
    dword.map(|v| v != 0).unwrap_or(true)
}

/// Are automatic update checks enabled? Absent = enabled (default 1).
pub fn check_updates_enabled() -> bool {
    let dword = CURRENT_USER
        .open(APP_KEY)
        .and_then(|k| k.get_u32(KEY_CHECK_UPDATES_ENABLED))
        .ok();
    update_check_enabled(dword)
}

pub fn set_check_updates_enabled(enabled: bool) -> Result<(), StorageError> {
    let key = CURRENT_USER.create(APP_KEY)?;
    key.set_u32(KEY_CHECK_UPDATES_ENABLED, u32::from(enabled))?;
    Ok(())
}

/// Timestamp (Unix seconds) of the last completed check, if any.
pub fn last_update_check() -> Option<u64> {
    CURRENT_USER
        .open(APP_KEY)
        .and_then(|k| k.get_u32(KEY_LAST_UPDATE_CHECK))
        .map(u64::from)
        .ok()
}

pub fn set_last_update_check(unix_seconds: u64) -> Result<(), StorageError> {
    let key = CURRENT_USER.create(APP_KEY)?;
    key.set_u32(KEY_LAST_UPDATE_CHECK, unix_seconds as u32)?;
    Ok(())
}

pub fn update_failures() -> u32 {
    CURRENT_USER
        .open(APP_KEY)
        .and_then(|k| k.get_u32(KEY_UPDATE_FAILURES))
        .unwrap_or(0)
}

pub fn set_update_failures(count: u32) -> Result<(), StorageError> {
    let key = CURRENT_USER.create(APP_KEY)?;
    key.set_u32(KEY_UPDATE_FAILURES, count)?;
    Ok(())
}

/// One-time first-run tray balloon latch (REG_DWORD under APP_KEY): 1 once
/// the shell accepted the "left-click toggles" balloon. Absent = not shown;
/// `reset_all` wipes it, so a reset replays the first-run hint.
pub const KEY_TRAY_FIRST_RUN_SHOWN: &str = "TrayFirstRunShown";

/// Pure decode of the persisted latch: only an explicit non-zero DWORD means
/// the balloon already showed (same dialect as `update_check_enabled`).
pub fn tray_first_run_shown_from(dword: Option<u32>) -> bool {
    dword.map(|v| v != 0).unwrap_or(false)
}

/// Has the first-run tray balloon already been shown? Absent = no.
pub fn tray_first_run_shown() -> bool {
    let dword = CURRENT_USER
        .open(APP_KEY)
        .and_then(|k| k.get_u32(KEY_TRAY_FIRST_RUN_SHOWN))
        .ok();
    tray_first_run_shown_from(dword)
}

pub fn set_tray_first_run_shown() -> Result<(), StorageError> {
    let key = CURRENT_USER.create(APP_KEY)?;
    key.set_u32(KEY_TRAY_FIRST_RUN_SHOWN, 1)?;
    Ok(())
}

/// Load the settings-window UI language. Default English.
pub fn load_ui_lang() -> crate::lang::Lang {
    let key = CURRENT_USER.open(APP_KEY).ok();
    key.as_ref()
        .and_then(|k| k.get_string(KEY_UI_LANG).ok())
        .map(|v| crate::lang::Lang::from_tag(&v))
        .unwrap_or_default()
}

/// Persist the settings-window UI language. `Ok(())` on success.
pub fn save_ui_lang(lang: crate::lang::Lang) -> Result<(), StorageError> {
    let key = CURRENT_USER.create(APP_KEY)?;
    key.set_string(KEY_UI_LANG, lang.tag())?;
    Ok(())
}

fn yes(v: bool) -> String {
    if v {
        "YES".into()
    } else {
        "NO".into()
    }
}

fn yes_parse(get: &impl Fn(&str) -> Option<String>, name: &str, def: bool) -> bool {
    match get(name).map(|v| v.trim().to_ascii_uppercase()) {
        None => def,
        Some(v) => match v.as_str() {
            "YES" | "TRUE" | "1" => true,
            "NO" | "FALSE" | "0" => false,
            _ => def, // malformed -> Avro resets to default
        },
    }
}

fn mode(get: &impl Fn(&str) -> Option<String>, def: PhoneticMode) -> PhoneticMode {
    match get("PhoneticMode") {
        None => def,
        Some(v) => v.parse().unwrap_or(def), // malformed -> Avro resets to default
    }
}

/// Pure mapping from a `(name -> REG_SZ string)` getter to `EngineOptions`,
/// with Avro's `uRegistrySettings.pas` defaults baked in — same names,
/// encoding, and defaults as `crates/tsf/src/settings.rs`. Malformed values
/// fall back to the default (Avro resets invalid YES/NO).
fn options_from_getter(get: &impl Fn(&str) -> Option<String>) -> EngineOptions {
    EngineOptions {
        enable_jo_nukta: yes_parse(get, "EnableJoNukta", false), // reg 'NO'
        pipe_to_dot: yes_parse(get, "PipeToDot", true),          // reg 'YES'
        autocorrect: yes_parse(get, "PhoneticAutoCorrect", true), // reg 'Yes'
        phonetic_mode: mode(get, PhoneticMode::Dict), // OUR default 'DICT' (deliberate divergence; classic registry default is 'CHAR')
        old_style_reph: yes_parse(get, "OldStyleReph", true), // reg 'Yes'
        vowel_formating: yes_parse(get, "VowelFormating", true), // reg 'Yes'
        automatically_fix_chandra: yes_parse(get, "AutomaticallyFixChandra", true), // reg 'Yes'
        numpad_bangla: yes_parse(get, "NumPadBangla", true), // reg 'Yes'
        full_old_style_typing: yes_parse(get, "FullOldStyleTyping", false), // reg 'No'
        show_prev_window: yes_parse(get, "ShowPrevWindow", true), // reg 'Yes'
        tab_browsing: yes_parse(get, "TabBrowsing", true), // reg 'YES'
        follow_caret: yes_parse(get, "FollowCaretByDefault", true), // reg 'Yes'
        save_candidate: yes_parse(get, "SaveCandidate", true), // reg 'YES'
        smart_rank: yes_parse(get, "SmartRank", false), // OUR option (next-word re-ranking, P0 plan); OFF by default (issue #6) — the LM pack still bundles, the user opts in
        // OUR extension; one GUI switch drives SaveCandidate + this key, so
        // an ABSENT value inherits SaveCandidate (twin of the DLL reader).
        restore_saved_candidate: match get("RestoreSavedCandidate")
            .map(|v| v.trim().to_ascii_uppercase())
            .as_deref()
        {
            Some("YES" | "TRUE" | "1") => true,
            Some("NO" | "FALSE" | "0") => false,
            _ => yes_parse(get, "SaveCandidate", true), // absent/malformed → merged default
        },
        // Next-word prediction (OUR extension, P0 plan); OFF by default
        // (issue #6) — opt in via the registry/GUI.
        predict: yes_parse(get, "Predict", false),
        // Fuzzy-on-miss — PARKED (G2 43.5% < 50% bar); default NO.
        fuzzy_match: yes_parse(get, "FuzzyMatch", false),
        // Word completion; OFF by default (issue #6) — opt in via the
        // registry/GUI.
        word_completion: yes_parse(get, "WordCompletion", false),
        lm_bigram_weight: 1.0, // SmartRank β — not registry-exposed (see tsf settings.rs)
    }
}

/// Load `EngineOptions` from the registry with Avro defaults.
pub fn load_options() -> EngineOptions {
    let key = CURRENT_USER.open(APP_KEY).ok();
    options_from_getter(&|name| key.as_ref().and_then(|k| k.get_string(name).ok()))
}

/// The system apps theme — HKCU\...\Themes\Personalize `AppsUseLightTheme`
/// (DWORD, 1 = light); absent = light. Read once at launch for the initial
/// visuals; the in-app toggle is session-local by design (the next launch
/// follows the OS again).
pub fn apps_use_light_theme() -> bool {
    CURRENT_USER
        .open("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize")
        .and_then(|k| k.get_u32("AppsUseLightTheme"))
        .map(|v| v != 0)
        .unwrap_or(true)
}

/// Light/dark of the taskbar surface itself (the tray badge must read
/// against it). Win11's single mode toggle writes both keys together, so
/// SystemUsesLightTheme is the honest answer and Apps is the fallback.
pub fn taskbar_uses_light_theme() -> bool {
    CURRENT_USER
        .open("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize")
        .and_then(|k| {
            k.get_u32("SystemUsesLightTheme")
                .or(k.get_u32("AppsUseLightTheme"))
        })
        .map(|v| v != 0)
        .unwrap_or(true)
}

/// Values the running host and TIP publish into the settings hive. A reset
/// keeps them: the host re-publishes BadgeHwnd/HostVersion only on its next
/// settings event and the DLL writes ModeOpen per mode switch, so deleting
/// them leaves the tray badge, the About host row and the input-mode mirror
/// dead until then. Twin of Persist.HostPublishedValues (C# settings app).
const HOST_PUBLISHED_VALUES: &[&str] = &[
    crate::badge::KEY_BADGE_HWND,
    crate::host_status::KEY_HOST_VERSION,
    "ModeOpen",
];

/// The value names a reset deletes: everything present except the
/// host-published mirror (case-insensitive, like the registry). Pure, so the
/// keep-list is unit-tested against a fake list - twin of Persist.ValuesToReset.
fn values_to_reset<'a>(present: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    present
        .into_iter()
        .filter(|n| {
            !HOST_PUBLISHED_VALUES
                .iter()
                .any(|keep| keep.eq_ignore_ascii_case(n))
        })
        .map(str::to_owned)
        .collect()
}

/// Delete the settings-owned values under `key` (the host/TIP mirror stays)
/// and every subkey. Returns false on the first failure.
///
/// The handle MUST be writable: `Key::open()` is read-only, so deletes on it
/// fail with access denied. `reset_all` therefore passes `create()`.
fn reset_key(key: &Key) -> bool {
    let Ok(values) = key.values() else {
        return false;
    };
    let present: Vec<String> = values.map(|(name, _)| name).collect();
    for name in values_to_reset(present.iter().map(String::as_str)) {
        if key.remove_value(&name).is_err() {
            return false;
        }
    }
    // No host data lives in subkeys today; a legacy subtree from classic
    // Avro is still reset (twin of the C# ResetAll). Collect first: the
    // iterator is index-based, and deleting while enumerating would skip
    // every other subkey.
    let Ok(subs) = key.keys() else {
        return false;
    };
    for sub in subs.collect::<Vec<String>>() {
        if key.remove_tree(&sub).is_err() {
            return false;
        }
    }
    true
}

/// Delete the settings-owned registry values (the host/TIP mirror stays) and
/// rewrite the Avro defaults. `user.dict` is deliberately kept (user data,
/// not settings); the caller bumps `SettingsVersion` afterwards. An absent
/// subtree is already clean.
pub fn reset_all() -> bool {
    // The value delete wipes SettingsVersion: capture it BEFORE and restore
    // monotonicity after the defaults land — the caller's bump then writes
    // prev+2, which no host has seen (§settings-reload).
    let prev_version = crate::reload::settings_version();
    // create(), not open(): open() returns a KEY_READ handle and every
    // remove_value/remove_tree on it would fail with access denied.
    if let Ok(key) = CURRENT_USER.create(APP_KEY) {
        if !reset_key(&key) {
            return false;
        }
    }
    // PRODUCT defaults (DICT + registry-default toggles), NOT the
    // classic-faithful `EngineOptions::default()` test base: a reset must
    // reproduce a fresh install AND the C# twin's ResetAll bytes
    // (Persist.ResetAll → Save(new EngineOptions())).
    if save(&EngineOptions::product_defaults()).is_err() {
        return false;
    }
    if let Ok(key) = CURRENT_USER.create(APP_KEY) {
        let _ = key.set_u32(
            crate::reload::SETTINGS_VERSION_VALUE,
            prev_version.wrapping_add(1),
        );
    }
    true
}

/// Write every `EngineOptions` value to the registry (REG_SZ "YES"/"NO" or
/// the PhoneticMode string). Creates the hive as needed. Every value is still
/// attempted on failure (the former `ok &= ...` behavior); the first failure
/// is returned, otherwise `Ok(())`.
pub fn save(options: &EngineOptions) -> Result<(), StorageError> {
    let key = CURRENT_USER.create(APP_KEY)?;
    let mut first = None;
    record_write(
        key.set_string("EnableJoNukta", yes(options.enable_jo_nukta)),
        &mut first,
    );
    record_write(
        key.set_string("PipeToDot", yes(options.pipe_to_dot)),
        &mut first,
    );
    record_write(
        key.set_string("PhoneticAutoCorrect", yes(options.autocorrect)),
        &mut first,
    );
    record_write(
        key.set_string("OldStyleReph", yes(options.old_style_reph)),
        &mut first,
    );
    record_write(
        key.set_string("VowelFormating", yes(options.vowel_formating)),
        &mut first,
    );
    record_write(
        key.set_string(
            "AutomaticallyFixChandra",
            yes(options.automatically_fix_chandra),
        ),
        &mut first,
    );
    record_write(
        key.set_string("NumPadBangla", yes(options.numpad_bangla)),
        &mut first,
    );
    record_write(
        key.set_string("FullOldStyleTyping", yes(options.full_old_style_typing)),
        &mut first,
    );
    record_write(
        key.set_string("ShowPrevWindow", yes(options.show_prev_window)),
        &mut first,
    );
    record_write(
        key.set_string("TabBrowsing", yes(options.tab_browsing)),
        &mut first,
    );
    record_write(
        key.set_string("FollowCaretByDefault", yes(options.follow_caret)),
        &mut first,
    );
    record_write(
        key.set_string("SaveCandidate", yes(options.save_candidate)),
        &mut first,
    );
    record_write(
        key.set_string("SmartRank", yes(options.smart_rank)),
        &mut first,
    );
    // One GUI switch (save_candidate) writes BOTH keys in sync for the DLL
    // readers; the two registry names stay for classic compatibility.
    record_write(
        key.set_string("RestoreSavedCandidate", yes(options.save_candidate)),
        &mut first,
    );
    record_write(key.set_string("Predict", yes(options.predict)), &mut first);
    record_write(
        key.set_string("FuzzyMatch", yes(options.fuzzy_match)),
        &mut first,
    );
    record_write(
        key.set_string("WordCompletion", yes(options.word_completion)),
        &mut first,
    );
    record_write(
        key.set_string(
            "PhoneticMode",
            match options.phonetic_mode {
                PhoneticMode::Dict => "DICT",
                PhoneticMode::Char => "CHAR",
                PhoneticMode::OnlyChar => "ONLYCHAR",
            },
        ),
        &mut first,
    );
    match first {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

/// The user-chosen locale tag for the Bangla profile: `bn-BD` (default) or
/// `bn-IN`. Stored as REG_SZ `LocaleTag`; anything else falls back to bn-BD.
pub const KEY_LOCALE_TAG: &str = "LocaleTag";

pub fn load_locale_tag() -> String {
    let key = CURRENT_USER.open(APP_KEY).ok();
    let tag = key
        .as_ref()
        .and_then(|k| k.get_string(KEY_LOCALE_TAG).ok())
        .unwrap_or_default();
    if tag.trim().eq_ignore_ascii_case("bn-IN") {
        "bn-IN".to_string()
    } else {
        "bn-BD".to_string()
    }
}

/// Persist the locale tag. `Ok(())` on success.
pub fn save_locale_tag(tag: &str) -> Result<(), StorageError> {
    let key = CURRENT_USER.create(APP_KEY)?;
    key.set_string(KEY_LOCALE_TAG, tag)?;
    Ok(())
}

/// Tray-mode mirror: the DLL publishes the OPENCLOSE state as REG_DWORD
/// `ModeOpen` (1 = Bangla, 0 = Latin) on every mode change. `None` = never
/// published — the tray keeps the active-keyboard-driven state.
pub fn mode_open() -> Option<bool> {
    let key = CURRENT_USER.open(APP_KEY).ok()?;
    key.get_u32("ModeOpen").ok().map(|v| v != 0)
}

/// Load the global preedit presentation. Default is shaped Bengali inline.
pub fn load_latin_preedit() -> bool {
    let key = CURRENT_USER.open(APP_KEY).ok();
    yes_parse(
        &|name| key.as_ref().and_then(|k| k.get_string(name).ok()),
        KEY_LATIN_PREEDIT,
        false,
    )
}

/// Persist the global preedit presentation. `Ok(())` on success.
pub fn save_latin_preedit(latin: bool) -> Result<(), StorageError> {
    let key = CURRENT_USER.create(APP_KEY)?;
    key.set_string(KEY_LATIN_PREEDIT, yes(latin))?;
    Ok(())
}

/// Load the touch-keyboard presence opt-in (tray checkmark, #188). Default
/// off — the host makes no `IFrameworkInputPane` query unless this is YES.
pub fn load_touch_keyboard_aware() -> bool {
    let key = CURRENT_USER.open(APP_KEY).ok();
    touch_keyboard_aware_from_getter(
        key.as_ref()
            .and_then(|k| k.get_string(KEY_TOUCH_KEYBOARD_AWARE).ok())
            .as_deref(),
    )
}

/// Pure decode of the persisted `TouchKeyboardAware` REG_SZ: absent, NO or
/// garbage → false (default off); YES/TRUE/1 → true. The C# twin is
/// `Core/Persist.cs::TouchKeyboardAwareFromGetter`.
pub fn touch_keyboard_aware_from_getter(raw: Option<&str>) -> bool {
    matches!(
        raw.map(|v| v.trim().to_ascii_uppercase()).as_deref(),
        Some("YES" | "TRUE" | "1")
    )
}

/// Persist the touch-keyboard presence opt-in. `Ok(())` on success.
pub fn save_touch_keyboard_aware(on: bool) -> Result<(), StorageError> {
    let key = CURRENT_USER.create(APP_KEY)?;
    key.set_string(KEY_TOUCH_KEYBOARD_AWARE, yes(on))?;
    Ok(())
}

/// Read the configured mode-switch hotkey `(vk_hex, mods)`; falls back to
/// the built-in Ctrl+F12 when absent or unreadable.
pub fn load_mode_switch_key() -> (String, String) {
    let key = CURRENT_USER.open(APP_KEY).ok();
    load_mode_switch_key_from_getter(&|name| key.as_ref().and_then(|k| k.get_string(name).ok()))
}

/// Getter-based core of [`load_mode_switch_key`], unit-testable.
fn load_mode_switch_key_from_getter(get: &impl Fn(&str) -> Option<String>) -> (String, String) {
    let vk = get(KEY_MODE_SWITCH_VK)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_MODE_SWITCH_VK.to_string());
    let mods = get(KEY_MODE_SWITCH_MODS)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_MODE_SWITCH_MODS.to_string());
    (vk, mods)
}

/// Persist the mode-switch hotkey `(vk, mods)` as REG_SZ. `Ok(())` on success.
pub fn save_mode_switch_key(vk: &str, mods: &str) -> Result<(), StorageError> {
    let key = CURRENT_USER.create(APP_KEY)?;
    // Preserve the old `&&` short-circuit: a failed VK write skips the mods.
    key.set_string(KEY_MODE_SWITCH_VK, vk)?;
    key.set_string(KEY_MODE_SWITCH_MODS, mods)?;
    Ok(())
}

/// HKCU Run key ("Start with Windows").
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// Value name for the config exe's auto-start.
const RUN_VALUE: &str = "AvroKeyboardConfig";

/// Whether the config exe is registered to auto-start (value == this exe's
/// path). Returns false if the value is absent or names something else.
pub fn start_with_windows() -> bool {
    if let Ok(key) = CURRENT_USER.open(RUN_KEY) {
        if let Ok(v) = key.get_string(RUN_VALUE) {
            if let Ok(exe) = std::env::current_exe() {
                return v
                    .trim_end_matches('\0')
                    .eq_ignore_ascii_case(&exe.to_string_lossy());
            }
        }
    }
    false
}

/// Enable/disable Start with Windows by setting (or removing) the Run value.
/// Best-effort; returns whether the operation succeeded.
pub fn set_start_with_windows(on: bool) -> bool {
    let Ok(key) = CURRENT_USER.create(RUN_KEY) else {
        return false;
    };
    if on {
        let Ok(exe) = std::env::current_exe() else {
            return false;
        };
        key.set_string(RUN_VALUE, exe.to_string_lossy()).is_ok()
    } else {
        match key.remove_value(RUN_VALUE) {
            Ok(()) => true,
            Err(_) => !start_with_windows(), // already removed -> success
        }
    }
}

/// "Let me use a different input method for each app window" — a WINDOWS
/// setting (per-window keyboard memory), surfaced here rather than
/// re-implemented. Storage (Win11 26100): `HKCU\Control Panel\Desktop\
/// UserPreferencesMask` (REG_BINARY), byte index 4, mask 0x80. The mask is
/// shared with unrelated visual-effect bits, so every write is a
/// read-modify-write of that single bit; anything shorter than 5 bytes is
/// treated as corrupt and left alone.
pub const PER_APP_MASK_KEY: &str = "Control Panel\\Desktop";
pub const PER_APP_MASK_VALUE: &str = "UserPreferencesMask";
const PER_APP_BYTE: usize = 4;
const PER_APP_BIT: u8 = 0x80;

/// Pure bit step (unit-testable, no registry): set/clear the per-app bit.
/// Returns whether the buffer actually changed.
fn apply_per_app_bit(mask: &mut [u8], on: bool) -> bool {
    if mask.len() <= PER_APP_BYTE {
        return false;
    }
    let before = mask[PER_APP_BYTE];
    if on {
        mask[PER_APP_BYTE] |= PER_APP_BIT;
    } else {
        mask[PER_APP_BYTE] &= !PER_APP_BIT;
    }
    mask[PER_APP_BYTE] != before
}

/// The `Set-WinLanguageBarOption` command line for the desired state (the
/// `$false` form is required — a bare switch can only turn the mode on).
fn per_app_cmdlet_command(on: bool) -> &'static str {
    if on {
        "Set-WinLanguageBarOption -UseLegacySwitchMode"
    } else {
        "Set-WinLanguageBarOption -UseLegacySwitchMode:$false"
    }
}

/// Push the switch through the OS-canonical cmdlet, which moves BOTH the
/// persisted mask bit and the live session — a bare registry write moves
/// only the former. Always run on Save, no early-exit: only the cmdlet
/// re-syncs a bit/session disagreement. Hidden PowerShell, best-effort.
fn push_per_app_via_cmdlet(on: bool) -> bool {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    std::process::Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-Command",
            per_app_cmdlet_command(on),
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map(|out| out.status.success())
        .unwrap_or(false)
}

/// Read the OS per-app input switch. `None` = unreadable (unexpected on a
/// real system; the GUI then shows unchecked but save still writes).
pub fn per_app_input() -> Option<bool> {
    let key = CURRENT_USER.open(PER_APP_MASK_KEY).ok()?;
    let mask = key.get_value(PER_APP_MASK_VALUE).ok()?;
    if mask.ty() != windows_registry::Type::Bytes || mask.len() <= PER_APP_BYTE {
        return None;
    }
    Some(mask[PER_APP_BYTE] & PER_APP_BIT != 0)
}

/// Write the OS per-app input switch. Primary path is the OS-canonical
/// cmdlet (moves the persisted bit AND the live session together); fallback
/// is a direct read-modify-write of the single bit (other bits preserved,
/// plus a `WM_SETTINGCHANGE` broadcast nudge — session picks it up at next
/// sign-in at the latest). Best-effort; returns success.
pub fn set_per_app_input(on: bool) -> bool {
    if push_per_app_via_cmdlet(on) {
        return true;
    }
    // PowerShell unavailable — persist the bit directly.
    let Ok(key) = CURRENT_USER.create(PER_APP_MASK_KEY) else {
        return false;
    };
    let current = match key.get_value(PER_APP_MASK_VALUE) {
        Ok(v) if v.ty() == windows_registry::Type::Bytes => v.to_vec(),
        _ => return false,
    };
    let mut mask = current;
    if !apply_per_app_bit(&mut mask, on) {
        return true; // already in the desired state (or corrupt) — no write
    }
    if key
        .set_bytes(PER_APP_MASK_VALUE, windows_registry::Type::Bytes, &mask)
        .is_err()
    {
        return false;
    }
    // Nudge the live session (best-effort; proven insufficient alone, but
    // harmless alongside the persisted bit).
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE,
    };
    // `SendMessageTimeoutW` is the broadcast-safe variant (a hung top-level
    // window must not hang the config exe); result intentionally ignored.
    // SAFETY: Win32 call with local in/out buffers and handles owned by this window/object; failures checked or explicitly ignored by design.
    unsafe {
        windows::Win32::UI::WindowsAndMessaging::SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            2000,
            None,
        );
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn getter_of<'a>(v: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |name| {
            v.iter()
                .find(|(k, _)| *k == name)
                .map(|(_, v)| v.to_string())
        }
    }

    #[test]
    fn absent_keys_use_defaults() {
        // Avro-faithful except phonetic_mode: OUR default is DICT.
        let o = options_from_getter(&|_| None);
        assert!(!o.enable_jo_nukta); // 'NO'
        assert!(o.pipe_to_dot); // 'YES'
        assert!(o.autocorrect); // 'Yes'
        assert_eq!(o.phonetic_mode, PhoneticMode::Dict); // OUR default
        assert!(o.old_style_reph); // 'Yes'
        assert!(o.vowel_formating); // 'Yes'
        assert!(o.automatically_fix_chandra); // 'Yes'
        assert!(o.numpad_bangla); // 'Yes'
        assert!(!o.full_old_style_typing); // 'No'
    }

    #[test]
    fn update_check_toggle_defaults_on_and_honors_zero() {
        assert!(update_check_enabled(None)); // absent = ON
        assert!(update_check_enabled(Some(1)));
        assert!(update_check_enabled(Some(2))); // any nonzero = ON
        assert!(!update_check_enabled(Some(0))); // explicit OFF
    }

    #[test]
    fn stored_values_override_defaults() {
        let o = options_from_getter(&getter_of(&[
            ("EnableJoNukta", "YES"),
            ("PipeToDot", "no"), // case-insensitive
            ("PhoneticMode", "Dict"),
        ]));
        assert!(o.enable_jo_nukta);
        assert!(!o.pipe_to_dot);
        assert_eq!(o.phonetic_mode, PhoneticMode::Dict);
        assert!(o.autocorrect); // untouched -> default
    }

    #[test]
    fn malformed_value_falls_back_to_default() {
        let o = options_from_getter(&getter_of(&[("EnableJoNukta", "maybe")]));
        assert!(!o.enable_jo_nukta);
        let o = options_from_getter(&getter_of(&[("PipeToDot", "garbage")]));
        assert!(o.pipe_to_dot);
        // The Smart trio defaults OFF: a malformed value must not turn any on.
        let o = options_from_getter(&getter_of(&[
            ("SmartRank", "garbage"),
            ("Predict", "maybe"),
            ("WordCompletion", ""),
        ]));
        assert!(!o.smart_rank);
        assert!(!o.predict);
        assert!(!o.word_completion);
    }

    #[test]
    fn latin_preedit_defaults_to_shaped_bengali() {
        assert!(!yes_parse(&|_| None, KEY_LATIN_PREEDIT, false));
        assert!(!yes_parse(
            &getter_of(&[(KEY_LATIN_PREEDIT, "garbage")]),
            KEY_LATIN_PREEDIT,
            false,
        ));
        assert!(yes_parse(
            &getter_of(&[(KEY_LATIN_PREEDIT, "YES")]),
            KEY_LATIN_PREEDIT,
            false,
        ));
    }

    #[test]
    fn touch_keyboard_aware_defaults_off() {
        // #188: the tray presence checkmark is opt-in — absent/garbage/NO
        // all read false; only YES/TRUE/1 turns it on.
        assert!(!touch_keyboard_aware_from_getter(None));
        assert!(!touch_keyboard_aware_from_getter(Some("garbage")));
        assert!(!touch_keyboard_aware_from_getter(Some("")));
        assert!(!touch_keyboard_aware_from_getter(Some(" no ")));
        assert!(!touch_keyboard_aware_from_getter(Some("0")));
        assert!(touch_keyboard_aware_from_getter(Some("YES")));
        assert!(touch_keyboard_aware_from_getter(Some(" true ")));
        assert!(touch_keyboard_aware_from_getter(Some("1")));
    }

    #[test]
    fn tray_first_run_flag_is_off_until_explicitly_set() {
        // The one-time balloon latch: absent / 0 = not yet shown; any other
        // DWORD = shown (same nonzero-reads-true dialect as the update toggle).
        assert!(!tray_first_run_shown_from(None));
        assert!(!tray_first_run_shown_from(Some(0)));
        assert!(tray_first_run_shown_from(Some(1)));
        assert!(tray_first_run_shown_from(Some(2)));
    }

    #[test]
    fn absent_mode_switch_defaults_to_f12() {
        // The out-of-box mode-switch hotkey is Ctrl+F12 (VK 0x7B + MOD_CTRL);
        // the values are pinned, not just compared to the constants.
        let (vk, mods) = load_mode_switch_key_from_getter(&|_| None);
        assert_eq!(vk, DEFAULT_MODE_SWITCH_VK);
        assert_eq!(mods, DEFAULT_MODE_SWITCH_MODS);
        assert_eq!(vk, "0x7B");
        assert_eq!(mods, "2");
    }

    #[test]
    fn stored_mode_switch_override_defaults() {
        let (vk, mods) = load_mode_switch_key_from_getter(&|name| match name {
            KEY_MODE_SWITCH_VK => Some("0xC0".into()),
            KEY_MODE_SWITCH_MODS => Some("1".into()),
            _ => None,
        });
        assert_eq!(vk, "0xC0");
        assert_eq!(mods, "1");
    }

    #[test]
    fn save_produces_roundtrippable_values() {
        // The exact REG_SZ strings `save` writes must satisfy the SAME reader
        // semantics, so a saved-then-loaded options struct is stable. We only
        // assert the toggles are expressed in the YES/NO dialect the DLL's
        // parser accepts (its `yes_parse` agrees with this crate's).
        let want = EngineOptions {
            enable_jo_nukta: true,
            pipe_to_dot: false,
            autocorrect: false,
            phonetic_mode: PhoneticMode::OnlyChar,
            old_style_reph: false,
            vowel_formating: false,
            automatically_fix_chandra: false,
            numpad_bangla: true,
            full_old_style_typing: true,
            show_prev_window: true,
            tab_browsing: true,
            follow_caret: true,
            save_candidate: true,
            smart_rank: false,
            restore_saved_candidate: true,
            predict: false,
            fuzzy_match: false,
            word_completion: false,
            lm_bigram_weight: 1.0,
        };
        // Encode via the same dialect the DLL's `options_from_getter` accepts.
        let encoded: Vec<(&str, &str)> = vec![
            ("EnableJoNukta", "YES"),
            ("PipeToDot", "NO"),
            ("PhoneticAutoCorrect", "NO"),
            ("PhoneticMode", "ONLYCHAR"),
            ("OldStyleReph", "NO"),
            ("VowelFormating", "NO"),
            ("AutomaticallyFixChandra", "NO"),
            ("NumPadBangla", "YES"),
            ("FullOldStyleTyping", "YES"),
            ("ShowPrevWindow", "YES"),
            ("TabBrowsing", "YES"),
            ("FollowCaretByDefault", "YES"),
            ("SaveCandidate", "YES"),
            ("SmartRank", "NO"), // saved NO must survive (explicit NO ≠ absent key: absent now defaults NO)
        ];
        let got = options_from_getter(&getter_of(&encoded));
        // Compare field-by-field (EngineOptions is not PartialEq).
        assert_eq!(got.enable_jo_nukta, want.enable_jo_nukta);
        assert_eq!(got.pipe_to_dot, want.pipe_to_dot);
        assert_eq!(got.autocorrect, want.autocorrect);
        assert_eq!(got.phonetic_mode, want.phonetic_mode);
        assert_eq!(got.old_style_reph, want.old_style_reph);
        assert_eq!(got.vowel_formating, want.vowel_formating);
        assert_eq!(
            got.automatically_fix_chandra,
            want.automatically_fix_chandra
        );
        assert_eq!(got.numpad_bangla, want.numpad_bangla);
        assert_eq!(got.full_old_style_typing, want.full_old_style_typing);
        assert_eq!(got.show_prev_window, want.show_prev_window);
        assert_eq!(got.tab_browsing, want.tab_browsing);
        assert_eq!(got.follow_caret, want.follow_caret);
        assert_eq!(got.save_candidate, want.save_candidate);
        assert_eq!(got.smart_rank, want.smart_rank);
        // RestoreSavedCandidate is absent in the encoded list and must
        // inherit SaveCandidate 'YES' (twin of the DLL).
        assert_eq!(got.restore_saved_candidate, want.restore_saved_candidate);
        // WordCompletion is absent in the encoded list and must fall back to
        // the OFF default rather than the old `true` fixture value.
        assert_eq!(got.word_completion, want.word_completion);
    }

    #[test]
    fn reset_defaults_match_absent_keys_and_the_csharp_twin() {
        // reset_all must rewrite PRODUCT defaults: the same state a fresh
        // install has (all keys absent → loader defaults) and the same bytes
        // the C# settings app writes (Persist.ResetAll → Save(new
        // EngineOptions())). Absent-keys read vs product_defaults(),
        // field by field.
        let absent = options_from_getter(&getter_of(&[]));
        let pd = EngineOptions::product_defaults();
        assert_eq!(pd.enable_jo_nukta, absent.enable_jo_nukta);
        assert_eq!(pd.pipe_to_dot, absent.pipe_to_dot);
        assert_eq!(pd.autocorrect, absent.autocorrect);
        assert_eq!(pd.phonetic_mode, absent.phonetic_mode);
        assert_eq!(pd.old_style_reph, absent.old_style_reph);
        assert_eq!(pd.vowel_formating, absent.vowel_formating);
        assert_eq!(
            pd.automatically_fix_chandra,
            absent.automatically_fix_chandra
        );
        assert_eq!(pd.numpad_bangla, absent.numpad_bangla);
        assert_eq!(pd.full_old_style_typing, absent.full_old_style_typing);
        assert_eq!(pd.show_prev_window, absent.show_prev_window);
        assert_eq!(pd.tab_browsing, absent.tab_browsing);
        assert_eq!(pd.follow_caret, absent.follow_caret);
        assert_eq!(pd.save_candidate, absent.save_candidate);
        assert_eq!(pd.smart_rank, absent.smart_rank);
        assert_eq!(pd.restore_saved_candidate, absent.restore_saved_candidate);
        assert_eq!(pd.predict, absent.predict);
        assert_eq!(pd.fuzzy_match, absent.fuzzy_match);
        assert_eq!(pd.word_completion, absent.word_completion);
        // Hand-mirrored from Core/EngineOptions.cs (the live C# reset path) —
        // a difference here is the M3 drift class (reset ≠ fresh install).
        assert!(matches!(pd.phonetic_mode, PhoneticMode::Dict));
        assert!(pd.numpad_bangla); // C# NumpadBangla = true; classic reg 'Yes'
        assert!(pd.old_style_reph); // C# OldStyleReph = true; reg 'Yes'
        assert!(pd.save_candidate); // merged toggle writes YES on both sides
                                    // Smart trio OFF by default (issue #6); the parked
                                    // fuzzy-on-miss stays NO too.
        assert!(!pd.predict && !pd.word_completion && !pd.smart_rank);
        assert!(!pd.fuzzy_match);
    }

    #[test]
    fn values_to_reset_keeps_the_host_published_mirror() {
        // Twin of the C# Persist.ValuesToReset: a reset drops settings-owned
        // values but keeps what the running host/TIP publish (the tray badge,
        // the About host row, the input-mode mirror). Registry value names
        // are case-insensitive, so the keep-list matches that way too.
        let present = [
            "EnableJoNukta",
            "BadgeHwnd",
            "hostversion",
            "ModeOpen",
            "SettingsVersion",
        ];
        assert_eq!(
            values_to_reset(present),
            vec!["EnableJoNukta".to_string(), "SettingsVersion".to_string()]
        );
    }

    #[test]
    fn per_app_bit_sets_byte4_0x80_only() {
        // Recorded live on Win11 26100: `9E 1E 07 80 12 00 00 00` off.
        let mut mask = [0x9Eu8, 0x1E, 0x07, 0x80, 0x12, 0x00, 0x00, 0x00];
        assert!(apply_per_app_bit(&mut mask, true));
        assert_eq!(mask, [0x9E, 0x1E, 0x07, 0x80, 0x92, 0x00, 0x00, 0x00]);
        // Already on -> no change reported (write path skips the broadcast).
        assert!(!apply_per_app_bit(&mut mask, true));
        assert!(apply_per_app_bit(&mut mask, false));
        assert_eq!(mask[PER_APP_BYTE], 0x12);
        // Neighbor bits in the same byte survive the round-trip.
        let mut mask2 = [0u8; 8];
        mask2[PER_APP_BYTE] = 0x12;
        apply_per_app_bit(&mut mask2, true);
        apply_per_app_bit(&mut mask2, false);
        assert_eq!(mask2[PER_APP_BYTE], 0x12);
    }

    #[test]
    fn per_app_bit_rejects_short_buffer() {
        let mut short = [0u8; 4];
        assert!(!apply_per_app_bit(&mut short, true));
        assert_eq!(short, [0u8; 4]);
    }

    #[test]
    fn per_app_cmdlet_spells_both_states() {
        assert_eq!(
            per_app_cmdlet_command(true),
            "Set-WinLanguageBarOption -UseLegacySwitchMode"
        );
        // Off MUST carry `:$false` — a bare switch cannot express it.
        assert_eq!(
            per_app_cmdlet_command(false),
            "Set-WinLanguageBarOption -UseLegacySwitchMode:$false"
        );
    }

    #[test]
    fn savers_return_storage_result_not_bool() {
        // Issue #104 item 2: compile-time pin of the eight simple savers'
        // Result<(), StorageError> signatures. This test cannot compile against
        // the old `-> bool` versions, so it fails before the fix by construction.
        let _: fn(bool) -> Result<(), StorageError> = set_check_updates_enabled;
        let _: fn(u64) -> Result<(), StorageError> = set_last_update_check;
        let _: fn(u32) -> Result<(), StorageError> = set_update_failures;
        let _: fn(crate::lang::Lang) -> Result<(), StorageError> = save_ui_lang;
        let _: fn(&EngineOptions) -> Result<(), StorageError> = save;
        let _: fn(&str) -> Result<(), StorageError> = save_locale_tag;
        let _: fn(bool) -> Result<(), StorageError> = save_latin_preedit;
        let _: fn(&str, &str) -> Result<(), StorageError> = save_mode_switch_key;
        let _: fn(bool) -> Result<(), StorageError> = save_touch_keyboard_aware;
    }

    #[test]
    fn savers_report_success_as_ok() {
        // Runtime half: a successful write is Ok(()), so a failure is visible
        // instead of collapsing to a bare `false`. Restore the original value.
        let before = check_updates_enabled();
        assert!(set_check_updates_enabled(true).is_ok());
        assert!(check_updates_enabled());
        assert!(set_check_updates_enabled(before).is_ok());
        assert_eq!(check_updates_enabled(), before);
    }

    #[test]
    fn per_app_live_registry_roundtrip_is_noop_safe() {
        // Touches the LIVE session but changes nothing: passes back the
        // value just read, so the cmdlet re-asserts the current state (net
        // zero mutation). Proves the read + primary write path work for real.
        let cur = per_app_input().unwrap_or(false);
        assert!(set_per_app_input(cur));
        assert_eq!(per_app_input(), Some(cur));
    }

    /// Regression for the reset_all blocker: `Key::open()` is read-only, so
    /// deletes on it fail with access denied. The helper must report that as
    /// false (never a silent success) and only a `create()` handle may clear
    /// the value and the nested subkey.
    ///
    /// Uses a SCRATCH key under HKCU, never reset_all(): that would wipe the
    /// developer's real settings.
    #[cfg(windows)]
    #[test]
    fn reset_key_needs_a_writable_handle() {
        let parent_path = r"Software\OmicronLab";
        let name = format!("AvroKeyboard-test-reset-{}", std::process::id());
        let path = format!(r"{parent_path}\{name}");
        // Drop a stale scratch key from a crashed earlier run.
        if let Ok(parent) = CURRENT_USER.create(parent_path) {
            let _ = parent.remove_tree(&name);
        }

        let key = CURRENT_USER.create(&path).expect("create scratch key");
        key.set_string("TestValue", "YES").expect("write value");
        let nested = key.create("Nested").expect("create nested subkey");
        nested.set_string("Inner", "1").expect("write nested value");
        drop(nested);
        drop(key);

        // Read-only handle: the deletes are denied, so no silent success.
        let read_only = CURRENT_USER.open(&path).expect("open read-only");
        assert!(
            !reset_key(&read_only),
            "read-only handle must not report a successful reset"
        );
        drop(read_only);

        // Writable handle: value and subkey tree both go.
        let writable = CURRENT_USER.create(&path).expect("open writable");
        assert!(reset_key(&writable));
        assert!(writable.get_string("TestValue").is_err());
        assert!(writable.keys().expect("list subkeys").next().is_none());
        drop(writable);

        if let Ok(parent) = CURRENT_USER.create(parent_path) {
            let _ = parent.remove_tree(&name);
        }
    }
}

//! The ONE table of settings defaults and registry value names shared by
//! every runtime that reads or writes the settings hive:
//!
//! * the config writer (`crates/config/src/persist.rs`),
//! * the TSF reader (`crates/tsf/src/settings.rs`),
//! * the WinUI settings app (`crates/config-winui/Core/EngineOptions.cs` and
//!   `Persist.cs`).
//!
//! The parser crate is the seam because config, tsf and parser-capi already
//! depend on it. These are the PRODUCT defaults (fresh install / reset), NOT
//! `EngineOptions::default()`: that stays the classic-faithful test base
//! (CHAR mode) and deliberately differs (see `EngineOptions::product_defaults`).
//!
//! Every row is `(registry value name, default value, C# mirror)`. The C#
//! property name is part of the row so the cross-language parity test
//! (`csharp_engine_options_initializers_match_the_rust_table`) can match
//! initializers by name instead of recomputing a mapping of its own.

use crate::engine::PhoneticMode;

// ---- registry value names ------------------------------------------------
//
// One spelling per value for every reader and writer. `APP_KEY` (the hive
// path) stays in each crate: it is not a setting.

pub const KEY_ENABLE_JO_NUKTA: &str = "EnableJoNukta";
pub const KEY_PIPE_TO_DOT: &str = "PipeToDot";
pub const KEY_PHONETIC_AUTOCORRECT: &str = "PhoneticAutoCorrect";
pub const KEY_PHONETIC_MODE: &str = "PhoneticMode";
pub const KEY_OLD_STYLE_REPH: &str = "OldStyleReph";
pub const KEY_VOWEL_FORMATING: &str = "VowelFormating";
pub const KEY_AUTOMATICALLY_FIX_CHANDRA: &str = "AutomaticallyFixChandra";
pub const KEY_NUMPAD_BANGLA: &str = "NumPadBangla";
pub const KEY_FULL_OLD_STYLE_TYPING: &str = "FullOldStyleTyping";
pub const KEY_SHOW_PREV_WINDOW: &str = "ShowPrevWindow";
pub const KEY_TAB_BROWSING: &str = "TabBrowsing";
pub const KEY_FOLLOW_CARET: &str = "FollowCaretByDefault";
pub const KEY_SAVE_CANDIDATE: &str = "SaveCandidate";
pub const KEY_SMART_RANK: &str = "SmartRank";
pub const KEY_RESTORE_SAVED_CANDIDATE: &str = "RestoreSavedCandidate";
pub const KEY_PREDICT: &str = "Predict";
pub const KEY_FUZZY_MATCH: &str = "FuzzyMatch";
pub const KEY_WORD_COMPLETION: &str = "WordCompletion";

pub const KEY_LATIN_PREEDIT: &str = "LatinPreedit";
pub const KEY_TOUCH_MODE_PILL: &str = "TouchModePill";
pub const KEY_TOUCH_KEYBOARD_AWARE: &str = "TouchKeyboardAware";
pub const KEY_MODE_SWITCH_VK: &str = "ModeSwitchVk";
pub const KEY_MODE_SWITCH_MODS: &str = "ModeSwitchMods";
pub const KEY_UI_LANG: &str = "UiLang";
pub const KEY_LOCALE_TAG: &str = "LocaleTag";
pub const KEY_CHECK_UPDATES_ENABLED: &str = "CheckUpdatesEnabled";
pub const KEY_DEBUG_LOGGING: &str = "DebugLogging";

/// Default mode-switch hotkey virtual key (F12 = VK_F12) as REG_SZ hex.
pub const DEFAULT_MODE_SWITCH_VK: &str = "0x7B";
/// Default mode-switch hotkey modifier bitmask (TF_MOD_*/MOD_* share bit
/// values; 2 = Ctrl) as REG_SZ decimal.
pub const DEFAULT_MODE_SWITCH_MODS: &str = "2";
/// Default settings-window UI language tag.
pub const DEFAULT_UI_LANG: &str = "en";
/// Default Bangla locale tag (the other accepted value is `bn-IN`).
pub const DEFAULT_LOCALE_TAG: &str = "bn-BD";

/// A default value tagged with the registry type it is stored as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DefaultValue {
    /// REG_SZ `YES`/`NO` (some readers also accept DWORD 1/0).
    Bool(bool),
    /// REG_SZ mode name: `DICT` / `CHAR` / `ONLYCHAR`.
    PhoneticMode(PhoneticMode),
    /// REG_SZ free text (hotkey hex, language/locale tags).
    Text(&'static str),
    /// REG_DWORD.
    U32(u32),
}

impl DefaultValue {
    pub fn as_bool(self) -> Option<bool> {
        match self {
            Self::Bool(v) => Some(v),
            _ => None,
        }
    }

    pub fn as_phonetic_mode(self) -> Option<PhoneticMode> {
        match self {
            Self::PhoneticMode(v) => Some(v),
            _ => None,
        }
    }

    pub fn as_text(self) -> Option<&'static str> {
        match self {
            Self::Text(v) => Some(v),
            _ => None,
        }
    }

    pub fn as_u32(self) -> Option<u32> {
        match self {
            Self::U32(v) => Some(v),
            _ => None,
        }
    }
}

/// One row of the defaults table.
#[derive(Debug, Clone, Copy)]
pub struct SettingDefault {
    /// Registry value name (REG_SZ unless `value` is `U32`).
    pub key: &'static str,
    /// The product default.
    pub value: DefaultValue,
    /// The `Core/EngineOptions.cs` property mirroring this value, when the
    /// setting is part of `EngineOptions`.
    pub cs_property: Option<&'static str>,
}

impl SettingDefault {
    const fn engine(key: &'static str, value: DefaultValue, cs_property: &'static str) -> Self {
        Self {
            key,
            value,
            cs_property: Some(cs_property),
        }
    }

    const fn other(key: &'static str, value: DefaultValue) -> Self {
        Self {
            key,
            value,
            cs_property: None,
        }
    }
}

/// The single source of truth. The `EngineOptions` rows come first (they are
/// mirrored by the C# app), then the other settings persist.rs and
/// tsf/settings.rs read.
pub const SETTINGS_DEFAULTS: &[SettingDefault] = &[
    // EngineOptions (registry-exposed; lm_bigram_weight is not persisted).
    SettingDefault::engine(
        KEY_ENABLE_JO_NUKTA,
        DefaultValue::Bool(false),
        "EnableJoNukta",
    ),
    SettingDefault::engine(KEY_PIPE_TO_DOT, DefaultValue::Bool(true), "PipeToDot"),
    SettingDefault::engine(
        KEY_PHONETIC_AUTOCORRECT,
        DefaultValue::Bool(true),
        "Autocorrect",
    ),
    SettingDefault::engine(
        KEY_PHONETIC_MODE,
        DefaultValue::PhoneticMode(PhoneticMode::Dict),
        "PhoneticMode",
    ),
    SettingDefault::engine(KEY_OLD_STYLE_REPH, DefaultValue::Bool(true), "OldStyleReph"),
    SettingDefault::engine(
        KEY_VOWEL_FORMATING,
        DefaultValue::Bool(true),
        "VowelFormating",
    ),
    SettingDefault::engine(
        KEY_AUTOMATICALLY_FIX_CHANDRA,
        DefaultValue::Bool(true),
        "AutomaticallyFixChandra",
    ),
    SettingDefault::engine(KEY_NUMPAD_BANGLA, DefaultValue::Bool(true), "NumpadBangla"),
    SettingDefault::engine(
        KEY_FULL_OLD_STYLE_TYPING,
        DefaultValue::Bool(false),
        "FullOldStyleTyping",
    ),
    SettingDefault::engine(
        KEY_SHOW_PREV_WINDOW,
        DefaultValue::Bool(true),
        "ShowPrevWindow",
    ),
    SettingDefault::engine(KEY_TAB_BROWSING, DefaultValue::Bool(true), "TabBrowsing"),
    SettingDefault::engine(KEY_FOLLOW_CARET, DefaultValue::Bool(true), "FollowCaret"),
    SettingDefault::engine(
        KEY_SAVE_CANDIDATE,
        DefaultValue::Bool(true),
        "SaveCandidate",
    ),
    // SmartRank + the next-word/word-completion trio stay OFF (issue #6).
    SettingDefault::engine(KEY_SMART_RANK, DefaultValue::Bool(false), "SmartRank"),
    SettingDefault::engine(
        KEY_RESTORE_SAVED_CANDIDATE,
        DefaultValue::Bool(true),
        "RestoreSavedCandidate",
    ),
    SettingDefault::engine(KEY_PREDICT, DefaultValue::Bool(false), "Predict"),
    SettingDefault::engine(KEY_FUZZY_MATCH, DefaultValue::Bool(false), "FuzzyMatch"),
    SettingDefault::engine(
        KEY_WORD_COMPLETION,
        DefaultValue::Bool(false),
        "WordCompletion",
    ),
    // Other settings duplicated across persist.rs / tsf settings.rs / C#.
    SettingDefault::other(KEY_LATIN_PREEDIT, DefaultValue::Bool(false)),
    SettingDefault::other(KEY_TOUCH_MODE_PILL, DefaultValue::Bool(true)),
    SettingDefault::other(KEY_TOUCH_KEYBOARD_AWARE, DefaultValue::Bool(false)),
    SettingDefault::other(
        KEY_MODE_SWITCH_VK,
        DefaultValue::Text(DEFAULT_MODE_SWITCH_VK),
    ),
    SettingDefault::other(
        KEY_MODE_SWITCH_MODS,
        DefaultValue::Text(DEFAULT_MODE_SWITCH_MODS),
    ),
    SettingDefault::other(KEY_UI_LANG, DefaultValue::Text(DEFAULT_UI_LANG)),
    SettingDefault::other(KEY_LOCALE_TAG, DefaultValue::Text(DEFAULT_LOCALE_TAG)),
    SettingDefault::other(KEY_CHECK_UPDATES_ENABLED, DefaultValue::U32(1)),
    SettingDefault::other(KEY_DEBUG_LOGGING, DefaultValue::Bool(false)),
];

/// The table row for `key`.
pub fn row(key: &str) -> Option<&'static SettingDefault> {
    SETTINGS_DEFAULTS.iter().find(|row| row.key == key)
}

/// The default for `key`, whatever its type.
///
/// Panics on a key that is not in the table: every caller passes one of the
/// `KEY_*` constants above, and the table tests cover all of them, so a miss
/// here is a typo, never user input.
fn value_of(key: &str) -> DefaultValue {
    row(key)
        .map(|r| r.value)
        .unwrap_or_else(|| panic!("settings_defaults: no row for {key:?}"))
}

fn typed<T>(key: &str, want: &str, got: Option<T>) -> T {
    got.unwrap_or_else(|| {
        panic!("settings_defaults: {key:?} is not a {want} setting");
    })
}

/// The boolean default for `key` (REG_SZ YES/NO).
pub fn bool_default(key: &str) -> bool {
    let v = value_of(key);
    typed(key, "bool", v.as_bool())
}

/// The `PhoneticMode` default for `key`.
pub fn phonetic_mode_default(key: &str) -> PhoneticMode {
    let v = value_of(key);
    typed(key, "PhoneticMode", v.as_phonetic_mode())
}

/// The REG_SZ text default for `key`.
pub fn text_default(key: &str) -> &'static str {
    let v = value_of(key);
    typed(key, "text", v.as_text())
}

/// The REG_DWORD default for `key`.
pub fn u32_default(key: &str) -> u32 {
    let v = value_of(key);
    typed(key, "u32", v.as_u32())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};

    /// Repository root: `crates/parser` -> two levels up.
    fn repo_root() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    // Repo-internal only: walks up from CARGO_MANIFEST_DIR to the workspace
    // root to read the C# twins. A packaged/published build of this crate
    // would not have those files, so these parity tests are for the repo.
    fn read_repo_file(rel: &str) -> String {
        let path = repo_root().join(rel);
        std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()))
    }

    fn cs_value(raw: &str) -> DefaultValue {
        match raw.trim() {
            "true" => DefaultValue::Bool(true),
            "false" => DefaultValue::Bool(false),
            "PhoneticMode.Dict" => DefaultValue::PhoneticMode(PhoneticMode::Dict),
            "PhoneticMode.Char" => DefaultValue::PhoneticMode(PhoneticMode::Char),
            "PhoneticMode.OnlyChar" => DefaultValue::PhoneticMode(PhoneticMode::OnlyChar),
            other => panic!("unhandled C# initializer value {other:?}"),
        }
    }

    /// `public bool Foo { get; set; } = true;` (one line, as the file is
    /// written) -> Foo => Bool(true).
    fn csharp_initializers(src: &str) -> BTreeMap<String, DefaultValue> {
        let re = regex::Regex::new(
            r"(?m)^\s*public\s+(?:bool|PhoneticMode)\s+(\w+)\s*\{\s*get;\s*set;\s*\}\s*=\s*([^;]+);",
        )
        .unwrap();
        re.captures_iter(src)
            .map(|c| (c[1].to_string(), cs_value(&c[2])))
            .collect()
    }

    #[test]
    fn table_keys_and_csharp_mirrors_are_unique() {
        let mut keys = BTreeSet::new();
        let mut props = BTreeSet::new();
        for row in SETTINGS_DEFAULTS {
            assert!(keys.insert(row.key), "duplicate table key {:?}", row.key);
            if let Some(prop) = row.cs_property {
                assert!(props.insert(prop), "duplicate C# mirror {prop:?}");
            }
        }
    }

    #[test]
    fn accessors_return_the_row_value() {
        // Pin a few values the product depends on: the Smart trio stays OFF
        // and DICT is the product mode (not the classic-faithful CHAR).
        assert_eq!(phonetic_mode_default(KEY_PHONETIC_MODE), PhoneticMode::Dict);
        assert!(!bool_default(KEY_SMART_RANK));
        assert!(!bool_default(KEY_PREDICT));
        assert!(!bool_default(KEY_WORD_COMPLETION));
        assert_eq!(text_default(KEY_MODE_SWITCH_VK), "0x7B");
        assert_eq!(u32_default(KEY_CHECK_UPDATES_ENABLED), 1);
    }

    #[test]
    fn csharp_engine_options_initializers_match_the_rust_table() {
        // PARK the C# side: read Core/EngineOptions.cs at test time and
        // compare every property initializer with the Rust table. Editing a
        // C# default, adding a property, or dropping one all fail here.
        let src = read_repo_file("crates/config-winui/Core/EngineOptions.cs");
        let cs: BTreeMap<String, DefaultValue> = csharp_initializers(&src);
        let rust: BTreeMap<String, DefaultValue> = SETTINGS_DEFAULTS
            .iter()
            .filter_map(|r| r.cs_property.map(|p| (p.to_string(), r.value)))
            .collect();
        assert_eq!(
            cs, rust,
            "Core/EngineOptions.cs initializers drifted from SETTINGS_DEFAULTS"
        );
    }

    #[test]
    fn csharp_persist_writes_exactly_the_engine_option_keys() {
        // The C# writer's key names are the same registry dialect the Rust
        // readers use; a rename on either side breaks the round trip.
        let src = read_repo_file("crates/config-winui/Core/Persist.cs");
        let re = regex::Regex::new(r#"yield\s+return\s*\(\s*"([^"]+)""#).unwrap();
        let cs: BTreeSet<String> = re.captures_iter(&src).map(|c| c[1].to_string()).collect();
        let rust: BTreeSet<String> = SETTINGS_DEFAULTS
            .iter()
            .filter(|r| r.cs_property.is_some())
            .map(|r| r.key.to_string())
            .collect();
        assert_eq!(
            cs, rust,
            "Persist.OptionPairs key names drifted from the table"
        );
    }

    #[test]
    fn csharp_persist_key_constants_match_the_rust_keys() {
        // Persist.cs cannot import the Rust table, so it declares its own
        // Key* constants. Tie them by NAME DERIVATION: Key<Camel> must equal
        // KEY_<SNAKE> with the same value - a rename on either side breaks
        // the derivation and drops the match count, a changed literal breaks
        // the value assert. C#-only keys (no Rust constant) are allowed.
        let rust_src = include_str!("settings_defaults.rs");
        let re_const = regex::Regex::new(r#"(?m)^pub const (KEY_\w+): &str = "([^"]+)";"#).unwrap();
        let rust: BTreeMap<String, String> = re_const
            .captures_iter(rust_src)
            .map(|c| (c[1].to_string(), c[2].to_string()))
            .collect();

        let cs_src = read_repo_file("crates/config-winui/Core/Persist.cs");
        let re_cs = regex::Regex::new(r#"public const string (Key\w+) = "([^"]+)";"#).unwrap();
        let mut matched: BTreeSet<String> = BTreeSet::new();
        for c in re_cs.captures_iter(&cs_src) {
            let cs_name = &c[1];
            let cs_value = &c[2];
            let mut snake = String::from("KEY_");
            for (i, ch) in cs_name.strip_prefix("Key").unwrap().chars().enumerate() {
                if ch.is_uppercase() && i > 0 {
                    snake.push('_');
                }
                snake.push(ch.to_ascii_uppercase());
            }
            if let Some(rust_value) = rust.get(&snake) {
                assert_eq!(rust_value, cs_value, "{cs_name} drifted from {snake}");
                matched.insert(snake);
            }
        }
        // The exact SET, not a count: a rename to a non-deriving name plus an
        // unrelated new constant that happens to derive another key would
        // keep a count at 8 while silently shifting coverage.
        let expected: BTreeSet<String> = [
            "KEY_DEBUG_LOGGING",
            "KEY_LATIN_PREEDIT",
            "KEY_LOCALE_TAG",
            "KEY_MODE_SWITCH_MODS",
            "KEY_MODE_SWITCH_VK",
            "KEY_TOUCH_KEYBOARD_AWARE",
            "KEY_TOUCH_MODE_PILL",
            "KEY_UI_LANG",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        assert_eq!(
            matched, expected,
            "the Persist.cs Key* constants no longer derive exactly the expected KEY_* set"
        );

        // The two Default* consts are default VALUES, not keys: they must
        // equal the table's defaults for the keys they name. Collected first
        // and count-checked - a regex that stops matching must fail, not
        // pass vacuously.
        let re_def = regex::Regex::new(r#"public const string Default(\w+) = "([^"]+)"#).unwrap();
        let defaults: Vec<_> = re_def.captures_iter(&cs_src).collect();
        assert_eq!(
            defaults.len(),
            2,
            "expected exactly 2 Default* constants in Persist.cs - did its format drift?"
        );
        for c in defaults {
            let mut snake = String::from("KEY_");
            for (i, ch) in c[1].chars().enumerate() {
                if ch.is_uppercase() && i > 0 {
                    snake.push('_');
                }
                snake.push(ch.to_ascii_uppercase());
            }
            let key = rust
                .get(&snake)
                .unwrap_or_else(|| panic!("Default{} names no KEY_* constant", &c[1]));
            assert_eq!(
                text_default(key),
                &c[2],
                "Default{} drifted from the table's default for {key}",
                &c[1]
            );
        }
    }

    /// Every `KEY_*` constant declared in this file resolves in the table.
    /// `value_of` PANICS on a miss and is called at runtime inside the TSF
    /// DLL's registry-read path, so a constant added without its row would
    /// be a crash, not a compile error - this test makes the "a miss here is
    /// a typo, never user input" comment mechanically enforced.
    #[test]
    fn every_key_constant_resolves_in_the_table() {
        let src = include_str!("settings_defaults.rs");
        let re = regex::Regex::new(r#"(?m)^pub const (KEY_\w+): &str = "([^"]+)";"#).unwrap();
        let keys: Vec<(String, String)> = re
            .captures_iter(src)
            .map(|c| (c[1].to_string(), c[2].to_string()))
            .collect();
        // Exact bijection, not a floor: every table row is keyed by a
        // constant, so a constant added without its row (or a row dropped
        // while another constant is added) fails here even when the total
        // stays plausible.
        assert_eq!(
            keys.len(),
            SETTINGS_DEFAULTS.len(),
            "KEY_* constant count drifted from the table row count"
        );
        let distinct: std::collections::BTreeSet<&str> =
            keys.iter().map(|(_, v)| v.as_str()).collect();
        assert_eq!(
            distinct.len(),
            keys.len(),
            "two KEY_* constants carry the same registry value"
        );
        for (name, value) in keys {
            let row = row(&value)
                .unwrap_or_else(|| panic!("{name} = {value:?} has no SETTINGS_DEFAULTS row"));
            assert_eq!(row.key, value, "{name} resolves to another row");
        }
    }
}

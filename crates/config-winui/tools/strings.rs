//! UI strings for the settings window, English + Bangla.
//!
//! One struct, two `static` tables: the compiler forces both tables to stay
//! field-complete, so a string can never be added in one language and missed
//! in the other. Static labels are fields; parameterized ones (counts, quoted
//! words, paths) are `Lang` methods below. Counts render in Bengali numerals
//! for the Bangla UI (`Lang::digits`).
//!
//! Voice: plain settings-app prose — short labels, factual subtitles, no
//! taglines. Technical terms that Bangla users know transliterated (সেভ,
//! ইমপোর্ট, হটকি, কীবোর্ড) stay transliterated on both sides.

use avro_keyboard_config::lang::Lang;

pub struct Strs {
    // Window + navigation.
    pub window_title: &'static str,
    pub nav_home: &'static str,
    pub nav_typing: &'static str,
    pub nav_dictionary: &'static str,
    pub nav_language: &'static str,
    pub nav_playground: &'static str,
    pub app_title: &'static str,
    pub app_subtitle: &'static str,
    pub nav_about: &'static str,

    // Troubleshoot page.
    pub nav_troubleshoot: &'static str,
    pub troubleshoot_subtitle: &'static str,
    pub troubleshoot_test_typing: &'static str,
    pub troubleshoot_copy_report: &'static str,
    pub troubleshoot_report_copied: &'static str,
    pub troubleshoot_row_typing: &'static str,
    pub troubleshoot_row_registration: &'static str,
    pub troubleshoot_row_input_list: &'static str,
    pub troubleshoot_row_dictionary: &'static str,
    pub troubleshoot_row_user_dict: &'static str,
    pub troubleshoot_typing_not_run: &'static str,
    pub troubleshoot_typing_pass_fmt: &'static str,
    pub troubleshoot_typing_fail_fmt: &'static str,
    pub troubleshoot_row_host: &'static str,
    pub troubleshoot_host_running_fmt: &'static str,
    pub troubleshoot_host_missing: &'static str,
    pub troubleshoot_row_active: &'static str,
    pub troubleshoot_probe_missing: &'static str,
    pub troubleshoot_active_bangla: &'static str,
    pub troubleshoot_active_english: &'static str,
    pub troubleshoot_active_none: &'static str,
    pub troubleshoot_active_query_failed: &'static str,
    pub troubleshoot_active_competitor: &'static str,
    pub troubleshoot_row_legacy: &'static str,
    pub troubleshoot_row_hotkey: &'static str,
    pub troubleshoot_hotkey_conflict: &'static str,
    pub troubleshoot_row_version: &'static str,
    pub troubleshoot_version_skew_fmt: &'static str,
    pub troubleshoot_legacy_running: &'static str,
    pub troubleshoot_row_other: &'static str,
    pub troubleshoot_other_present_fmt: &'static str,
    pub troubleshoot_footer: &'static str,
    pub troubleshoot_status_ok: &'static str,
    pub troubleshoot_status_warn: &'static str,
    pub troubleshoot_status_fail: &'static str,
    pub troubleshoot_status_unknown: &'static str,
    pub troubleshoot_typing_error_fmt: &'static str,
    pub troubleshoot_na_fmt: &'static str,
    pub troubleshoot_na_no_bangla_hkl: &'static str,
    pub troubleshoot_na_no_notepad: &'static str,
    pub troubleshoot_na_notepad_running: &'static str,
    pub troubleshoot_na_foreground_refused: &'static str,
    pub troubleshoot_na_hkl_not_taken: &'static str,
    pub troubleshoot_na_post_refused: &'static str,
    pub troubleshoot_na_english_mode: &'static str,
    pub troubleshoot_next_registration: &'static str,
    pub troubleshoot_next_input_list: &'static str,
    pub troubleshoot_next_dictionary: &'static str,
    pub troubleshoot_next_user_dict: &'static str,
    pub troubleshoot_next_host: &'static str,

    // Header actions.
    pub rerun_checks: &'static str,
    pub checks_rerun: &'static str,
    pub btn_import: &'static str,
    pub btn_export: &'static str,

    // Buttons.
    pub btn_add: &'static str,
    pub btn_discard: &'static str,
    pub btn_save: &'static str,
    pub btn_cancel: &'static str,
    pub btn_confirm_reset: &'static str,
    pub btn_reset: &'static str,
    pub btn_change: &'static str,
    pub btn_clear: &'static str,
    pub btn_teach: &'static str,
    pub btn_clear_history: &'static str,
    pub btn_open_playground: &'static str,
    pub btn_open_dictionary: &'static str,
    pub btn_open: &'static str,
    pub btn_open_folder: &'static str,
    pub btn_start_host: &'static str,
    pub btn_close_legacy: &'static str,
    pub btn_switch_bangla: &'static str,
    pub btn_restart_host: &'static str,
    pub btn_change_key: &'static str,
    pub btn_avro: &'static str,
    pub btn_english: &'static str,
    pub btn_repair: &'static str,
    pub btn_switch: &'static str,
    pub btn_copy_fix: &'static str,
    pub chip_custom: &'static str,

    // On/Off caption + theme dropdown labels.
    pub on: &'static str,
    pub off: &'static str,
    pub theme_system: &'static str,
    pub theme_dark: &'static str,
    pub theme_light: &'static str,

    // Home.
    pub home_sub: &'static str,
    pub input_live_avro_sub: &'static str,
    pub input_live_english_sub: &'static str,
    pub health_ok_title: &'static str,
    pub health_ok_sub: &'static str,
    pub health_fail_one_fmt: &'static str,
    pub health_fail_many_fmt: &'static str,
    pub health_fail_sub: &'static str,
    pub health_unknown_sub: &'static str,
    pub a11y_switch_input: &'static str,
    pub section_display: &'static str,
    pub theme_title: &'static str,
    pub theme_sub: &'static str,
    pub section_status: &'static str,
    pub section_recovery: &'static str,
    pub current_input_title: &'static str,
    pub quick_title: &'static str,
    pub quick_sub: &'static str,
    pub reset_title: &'static str,
    pub reset_sub: &'static str,
    pub reset_armed_note: &'static str,
    pub reset_done: &'static str,
    pub reset_failed: &'static str,
    pub repair_already: &'static str,
    pub repair_added: &'static str,
    pub health_reg_hive_machine: &'static str,
    pub health_reg_hive_user: &'static str,
    pub health_reg_ok_fmt: &'static str,
    pub health_reg_missing_fmt: &'static str,
    pub health_user_dict_unreadable_fmt: &'static str,
    pub health_reg_none: &'static str,

    // Dictionary.
    pub dict_discarded: &'static str,
    pub dict_save_failed: &'static str,
    pub remember_title: &'static str,
    pub remember_sub: &'static str,
    pub section_entries: &'static str,
    pub ph_filter: &'static str,
    pub ph_key: &'static str,
    pub ph_value: &'static str,
    pub empty_dict: &'static str,
    pub empty_filter: &'static str,
    pub empty_hint: &'static str,

    // Typing.
    pub section_phonetic: &'static str,
    pub auto_title: &'static str,
    pub auto_sub: &'static str,
    pub jonukta_title: &'static str,
    pub jonukta_sub: &'static str,
    pub pipe_title: &'static str,
    pub pipe_sub: &'static str,
    pub section_suggestions: &'static str,
    pub mode_title: &'static str,
    pub mode_sub: &'static str,
    pub mode_dict: &'static str,
    pub mode_char: &'static str,
    pub mode_only: &'static str,
    pub preview_title: &'static str,
    pub preview_sub: &'static str,
    pub tab_title: &'static str,
    pub tab_sub: &'static str,
    pub caret_title: &'static str,
    pub caret_sub: &'static str,
    pub section_experimental: &'static str,
    pub smart_title: &'static str,
    pub smart_sub: &'static str,
    pub predict_title: &'static str,
    pub predict_sub: &'static str,
    pub complete_title: &'static str,
    pub complete_sub: &'static str,
    pub section_compat: &'static str,
    pub latin_title: &'static str,
    pub latin_sub: &'static str,
    pub saved_generic: &'static str,
    pub save_failed: &'static str,

    // Language & Keys.
    pub section_locale: &'static str,
    pub locale_bd_sub: &'static str,
    pub locale_in_sub: &'static str,
    pub section_windows: &'static str,
    pub perapp_title: &'static str,
    pub perapp_sub: &'static str,
    pub perapp_saved: &'static str,
    pub section_hotkey: &'static str,
    pub hotkey_title: &'static str,
    pub hotkey_sub: &'static str,
    pub capture_prompt: &'static str,
    pub pill_title: &'static str,
    pub pill_sub: &'static str,
    pub pill_apps_title: &'static str,
    pub pill_apps_sub: &'static str,
    pub pill_apps_empty: &'static str,
    pub pill_apps_remove: &'static str,
    pub tkb_title: &'static str,
    pub tkb_sub: &'static str,
    pub section_app_lang: &'static str,
    pub applang_en_title: &'static str,
    pub applang_en_sub: &'static str,
    pub applang_bn_title: &'static str,
    pub applang_bn_sub: &'static str,
    pub lang_saved: &'static str,
    pub section_startup: &'static str,
    pub startup_title: &'static str,
    pub startup_sub: &'static str,

    // Playground.
    pub section_playground: &'static str,
    pub ph_playground: &'static str,
    pub pg_output: &'static str,
    pub pg_candidates: &'static str,
    pub pg_none: &'static str,
    pub pg_note_db: &'static str,
    pub recent_title: &'static str,
    pub recent_empty_title: &'static str,
    pub recent_empty_sub: &'static str,

    // Status line.
    pub import_cancelled: &'static str,
    pub export_cancelled: &'static str,
    pub selfheal_added: &'static str,

    // Pane footer.
    pub footer_active: &'static str,
    pub english: &'static str,

    // About.
    pub about_updates_desc: &'static str,
    pub about_helper: &'static str,
    pub about_auto_checks_header: &'static str,
    pub about_auto_title: &'static str,
    pub about_auto_sub: &'static str,
    pub about_version_prefix: &'static str,
    pub about_version_base_suffix: &'static str,
    pub about_last_check: &'static str,
    pub about_check_requested: &'static str,
    pub about_host_not_running: &'static str,
    pub about_update_save_failed: &'static str,

    // Pop-up messages and small status lines that were hard-coded in English.
    // Keys ending in _fmt are string.Format patterns ({0} = the value).
    pub msg_saved: &'static str,
    pub msg_setting_save_failed: &'static str,
    pub msg_perapp_failed: &'static str,
    pub msg_startup_failed: &'static str,
    pub msg_hotkey_key_invalid: &'static str,
    pub msg_hotkey_needs_modifier: &'static str,
    pub msg_hotkey_saved: &'static str,
    pub hotkey_bare_title: &'static str,
    pub hotkey_bare_body: &'static str,
    pub hotkey_bare_use: &'static str,
    pub msg_hotkey_register_failed: &'static str,
    pub msg_locale_entry_fmt: &'static str,
    pub msg_dict_key_value_required: &'static str,
    pub msg_dict_saved: &'static str,
    pub msg_save_error_fmt: &'static str,
    pub msg_imported_fmt: &'static str,
    pub msg_import_error_fmt: &'static str,
    pub msg_dict_exported: &'static str,
    pub msg_export_error_fmt: &'static str,
    pub msg_version_copied: &'static str,
    pub msg_repair_copied: &'static str,
    pub msg_repair_failed: &'static str,
    pub msg_repair_removed: &'static str,
    pub msg_close_legacy_failed: &'static str,
    pub msg_unexpected_error_fmt: &'static str,
    pub msg_bangla_active: &'static str,
    pub msg_bangla_activate_failed: &'static str,
    pub msg_english_active: &'static str,
    pub msg_english_layout_missing: &'static str,
    pub footer_switches_to_english_fmt: &'static str,
    pub footer_switches_to_bangla_fmt: &'static str,
    pub footer_switches_mode_fmt: &'static str,
    pub dirty_one_fmt: &'static str,
    pub dirty_many_fmt: &'static str,
    pub dirty_staged: &'static str,
    pub entries_count_fmt: &'static str,
    pub lang_card_header: &'static str,
    pub locale_card_header: &'static str,
    pub pg_engine_offline: &'static str,
    pub pg_engine_offline_detail: &'static str,
    pub picker_dict_type: &'static str,
    pub picker_text_type: &'static str,

    // Runtime repair (Windows App SDK runtime missing at startup).
    pub runtime_repair_title: &'static str,
    pub runtime_repair_body: &'static str,
    pub runtime_install_progress: &'static str,
    pub runtime_download_failed: &'static str,
    pub runtime_hash_failed: &'static str,
    pub runtime_install_failed: &'static str,
    pub runtime_install_cancelled: &'static str,
    pub runtime_installed: &'static str,
    pub runtime_link_copied: &'static str,

    // Fatal-error fallback (unhandled exception; logging may be off).
    pub fatal_error_title: &'static str,
    pub fatal_error_body: &'static str,
    pub btn_install_now: &'static str,
    pub btn_copy_link: &'static str,
    pub btn_close: &'static str,
}

pub static EN: Strs = Strs {
    window_title: "Avro Keyboard for Windows · Settings",
    nav_home: "Home",
    nav_typing: "Typing",
    nav_dictionary: "Dictionary",
    nav_language: "Language & Keys",
    nav_playground: "Engine test",
    app_title: "Avro Keyboard for Windows",
    app_subtitle: "Settings",
    nav_about: "About",

    nav_troubleshoot: "Troubleshoot",
    troubleshoot_subtitle: "Checks that Avro is registered, enabled and can type Bangla.",
    troubleshoot_test_typing: "Test typing",
    troubleshoot_copy_report: "Copy report",
    troubleshoot_report_copied: "Report copied.",
    troubleshoot_row_typing: "Bangla typing",
    troubleshoot_row_registration: "Keyboard registration",
    troubleshoot_row_input_list: "Keyboard list",
    troubleshoot_row_dictionary: "Word database",
    troubleshoot_row_user_dict: "Your dictionary",
    troubleshoot_typing_not_run: "Run the test to confirm Bangla types in a normal app.",
    troubleshoot_typing_pass_fmt: "Typing test passed. The probe produced {0}.",
    troubleshoot_typing_fail_fmt: "Typing test failed. The probe produced {0} instead of Bangla.",
    troubleshoot_row_host: "Background host",
    troubleshoot_host_running_fmt: "AvroKeyboardHost.exe running · {0}.",
    troubleshoot_host_missing: "The background host is not running, so the keyboard cannot compose.",
    troubleshoot_row_active: "Active input (session)",
    troubleshoot_probe_missing: "This check did not report a result.",
    troubleshoot_active_bangla: "Avro is selected and in Bangla mode.",
    troubleshoot_active_english: "Avro is selected but in English mode. Press Ctrl+F12 to switch.",
    troubleshoot_active_none: "An English keyboard is active.",
    troubleshoot_active_query_failed: "Could not query the active input.",
    troubleshoot_active_competitor: "Another Bangla keyboard is active.",
    troubleshoot_row_legacy: "Old Avro 5.6",
    troubleshoot_row_hotkey: "Mode switch (Ctrl+F12)",
    troubleshoot_hotkey_conflict: "Ctrl+F12 could not be registered. Another app may be using it - pick another key in Language & Keys.",
    troubleshoot_row_version: "Host version",
    troubleshoot_version_skew_fmt: "The running host is {0}, the installed one is {1}. Restart it to load the update.",
    troubleshoot_legacy_running: "Avro 5.6 is also running. Two engines compete for your keystrokes.",
    troubleshoot_row_other: "Other language",
    troubleshoot_other_present_fmt: "Avro is also enabled for {0}, so Win+Space shows it twice.",
    troubleshoot_footer: "The typing test opens a scratch Notepad and checks that Bangla comes out. It is the only check that can prove Bangla is typable.",
    troubleshoot_status_ok: "OK",
    troubleshoot_status_warn: "Warning",
    troubleshoot_status_fail: "Failed",
    troubleshoot_status_unknown: "Unknown",
    troubleshoot_typing_error_fmt: "The typing test hit an error: {0}",
    troubleshoot_na_fmt: "Could not run the test. {0}",
    troubleshoot_na_no_bangla_hkl: "No Bangla keyboard is registered.",
    troubleshoot_na_no_notepad: "The probe app did not open.",
    troubleshoot_na_notepad_running: "Notepad is already open. Close it and try again.",
    troubleshoot_na_foreground_refused: "Another window kept the focus.",
    troubleshoot_na_hkl_not_taken: "The Bangla input method did not activate.",
    troubleshoot_na_post_refused: "The language switch was refused.",
    troubleshoot_na_english_mode: "Avro is in English mode. Press Ctrl+F12 first.",
    troubleshoot_next_registration: "Press Copy fix and run the command as administrator.",
    troubleshoot_next_input_list: "Press Repair to add it.",
    troubleshoot_next_dictionary: "Reinstall Avro Keyboard.",
    troubleshoot_next_user_dict: "Open the folder and check the file.",
    troubleshoot_next_host: "Start Avro Keyboard from the Start menu.",

    rerun_checks: "Re-run checks",
    checks_rerun: "Checks done.",
    btn_import: "Import…",
    btn_export: "Export…",

    btn_add: "Add",
    btn_discard: "Discard",
    btn_save: "Save",
    btn_cancel: "Cancel",
    btn_confirm_reset: "Confirm reset",
    btn_reset: "Reset…",
    btn_change: "Change…",
    btn_clear: "Clear",
    btn_teach: "+ Teach this word",
    btn_clear_history: "Clear history",
    btn_open_playground: "Open engine test",
    btn_open_dictionary: "Open Dictionary",
    btn_open: "Open",
    btn_open_folder: "Open folder",
    btn_start_host: "Start host",
    btn_close_legacy: "Close Avro 5.6",
    btn_switch_bangla: "Switch to Bangla",
    btn_restart_host: "Restart host",
    btn_change_key: "Change key",
    btn_avro: "Avro Bangla",
    btn_english: "English",
    btn_repair: "Repair",
    btn_switch: "Switch",
    btn_copy_fix: "Copy fix",
    chip_custom: "Custom layout",

    on: "On",
    off: "Off",
    theme_system: "System",
    theme_dark: "Dark",
    theme_light: "Light",

    section_status: "STATUS",
    home_sub: "System status and the live input action.",
    input_live_avro_sub: "Phonetic Bangla typing is active for this session.",
    input_live_english_sub: "English typing is active. Avro is idle.",
    health_ok_title: "Install checks passed",
    health_ok_sub: "Registration, input list and dictionaries look healthy.",
    health_fail_one_fmt: "{0} check needs attention",
    health_fail_many_fmt: "{0} checks need attention",
    health_fail_sub: "Fix the flagged rows below.",
    health_unknown_sub: "Some probes could not run on this machine.",
    a11y_switch_input: "Switch input",
    section_display: "DISPLAY",
    theme_title: "Theme",
    theme_sub: "Settings-window appearance only.",
    section_recovery: "RECOVERY",
    current_input_title: "Current input",
    quick_title: "PAGES",
    quick_sub: "Open other pages.",
    reset_title: "Reset all settings",
    reset_sub: "Restores defaults. Cannot be undone.",
    reset_armed_note: "Deletes registry values and restores defaults. Keeps user.dict.",
    reset_done: "Settings reset. Open apps pick it up on the next keystroke.",
    reset_failed: "Reset failed. Registry is not writable.",
    repair_already: "Keyboard is already in the input list.",
    repair_added: "Keyboard added. Select it with Win+Space.",
    health_reg_hive_machine: "per-machine HKLM",
    health_reg_hive_user: "per-user HKCU",
    health_reg_ok_fmt: "TIP registered ({0}): {1}",
    health_reg_missing_fmt: "Registered DLL is missing ({0}): {1}. Reinstall or re-register.",
    health_user_dict_unreadable_fmt: "Could not read user.dict: {0}",
    health_reg_none: "TIP is not registered (HKLM or HKCU).",

    dict_discarded: "Discarded.",
    dict_save_failed: "Save failed. Could not write user.dict.",
    remember_title: "Remember picked words",
    remember_sub: "Picked words appear first next time.",
    section_entries: "ENTRIES",
    ph_filter: "Filter",
    ph_key: "English word",
    ph_value: "Bangla word",
    empty_dict: "No entries yet",
    empty_filter: "No entries match the filter",
    empty_hint: "Add one above, or import a file.",

    section_phonetic: "PHONETIC TYPING",
    auto_title: "Auto-correction",
    auto_sub: "Applies autodict corrections at word boundaries. Default: on.",
    jonukta_title: "Shift+J types Jo + Nukta",
    jonukta_sub: "Example: জ়মিন. Default: off.",
    pipe_title: "The | key types a period",
    pipe_sub: "| maps to a plain period. Default: on.",
    section_suggestions: "SUGGESTIONS",
    mode_title: "Default suggestion",
    mode_sub: "Which candidate is selected first.",
    mode_dict: "Dictionary default",
    mode_char: "Character default",
    mode_only: "Character only",
    preview_title: "Show the preview window",
    preview_sub: "When off, typing is character-only and the options below are off. Default: on.",
    tab_title: "Use Tab to browse suggestions",
    tab_sub: "Same as the Down Arrow key. Default: on.",
    caret_title: "Preview window follows the caret",
    caret_sub: "Default: on.",
    section_experimental: "EXPERIMENTAL",
    smart_title: "Order suggestions by frequency and context",
    smart_sub: "Bundles common words to the top and weighs what usually follows the current word. Default: off.",
    predict_title: "Next-word prediction",
    predict_sub: "Suggests the next word after you commit a word. Predictions chain into sentences. Default: off.",
    complete_title: "Word completion",
    complete_sub: "Suggests longer words that start with your input. Exact matches stay first. Default: off.",
    section_compat: "COMPATIBILITY",
    latin_title: "Latin preview while typing",
    latin_sub: "Shows raw Latin letters in apps that cannot shape Bengali while typing. Default off shows shaped Bengali.",
    saved_generic: "Saved. Open apps pick it up on the next keystroke.",
    save_failed: "Save failed. Registry is not writable.",

    section_locale: "LANGUAGE ENTRY",
    locale_bd_sub: "Win+Space shows one Bangla entry for this locale.",
    locale_in_sub: "For Indian Bangla use.",
    section_windows: "WINDOWS SETTING",
    perapp_title: "Use a different input per app window",
    perapp_sub: "Each app remembers its keyboard. This is a Windows setting.",
    perapp_saved: "Saved. No sign-out needed.",
    section_hotkey: "MODE-SWITCH HOTKEY",
    hotkey_title: "Switch between Bangla and English",
    hotkey_sub: "Works in any app. Press a new combination to change it.",
    capture_prompt: "Press the new keys. Esc cancels.",
    pill_title: "Show the অ ⇄ EN mode pill",
    pill_sub: "A floating pill near the typing cursor that switches Bangla/English with a tap. Useful on touch screens. Default on.",
    pill_apps_title: "Hide the mode pill in specific apps",
    pill_apps_sub: "Right-click the pill in an app to hide it there. Apps where the pill is hidden are listed here.",
    pill_apps_empty: "No apps hidden.",
    pill_apps_remove: "Show the pill in this app",
    tkb_title: "Show touch-keyboard state in the tray",
    tkb_sub: "When the Windows touch keyboard is open, the Avro tray menu shows it as checked. Default off.",
    section_app_lang: "SETTINGS WINDOW LANGUAGE",
    applang_en_title: "English",
    applang_en_sub: "Use English in this window.",
    applang_bn_title: "বাংলা",
    applang_bn_sub: "এই সেটিংস উইন্ডো বাংলায় দেখানো হবে।",
    lang_saved: "Saved.",
    section_startup: "STARTUP",
    startup_title: "Start Avro Keyboard at login",
    startup_sub: "Keeps the tray icon and hotkey ready after sign-in.",

    section_playground: "TEST THE ENGINE",
    ph_playground: "Type roman letters",
    pg_output: "Output",
    pg_candidates: "Candidates",
    pg_none: "Type above.",
    pg_note_db: "No Database.db3. Character-only preview.",
    recent_title: "RECENT",
    recent_empty_title: "Nothing yet",
    recent_empty_sub: "Newest committed words first.",

    import_cancelled: "Import cancelled.",
    export_cancelled: "Export cancelled.",
    selfheal_added: "Keyboard added. Select it with Win+Space.",

    footer_active: "Avro active",
    english: "English",

    about_updates_desc: "Checks GitHub for new Avro versions. The tray shows a notification when one is available.",
    about_helper: "Type English letters and Avro Keyboard writes Bangla phonetically. A Rust port of the classic Avro Keyboard.",
    about_auto_checks_header: "AUTOMATIC CHECKS",
    about_auto_title: "Automatic update checks",
    about_auto_sub: "Checks GitHub for new Avro versions about once a day: every 24 hours plus up to 2 hours of spread. A failed check retries after 1 hour, then 6, then 24 hours. Turn off to stop all automatic checks.",
    about_version_prefix: "Version ",
    about_version_base_suffix: " (base)",
    about_last_check: "Last check: ",
    about_check_requested: "Check requested. The tray will notify you when it finishes.",
    about_host_not_running: "The Avro Keyboard host is not running. Launch AvroKeyboardHost.exe from the install folder, then try again.",
    about_update_save_failed: "Could not save the update setting. Check that the registry is writable, then try again.",
    msg_saved: "Saved.",
    msg_setting_save_failed: "Could not save the setting.",
    msg_perapp_failed: "Could not change the Windows setting.",
    msg_startup_failed: "Could not change the start-with-Windows setting.",
    msg_hotkey_key_invalid: "Only letters, digits and F1–F24 can be the hotkey key.",
    msg_hotkey_needs_modifier: "Add Ctrl, Alt or Shift. A bare letter or digit cannot be typed anywhere.",
    msg_hotkey_saved: "Hotkey saved. It takes effect now.",
    hotkey_bare_title: "Use {0} on its own?",
    hotkey_bare_body: "{0} alone (no Ctrl, Alt or Shift) takes the key in every app while Avro runs. Browser shortcuts, editors and games stop seeing it. If another app already uses it, it will not work either. Use it anyway?",
    hotkey_bare_use: "Use it",
    msg_hotkey_register_failed: "Saved, but the hotkey didn't register — another app may already use it.",
    msg_locale_entry_fmt: "Language entry: {0}.",
    msg_dict_key_value_required: "Both the English key and the বাংলা value are required.",
    msg_dict_saved: "Dictionary saved.",
    msg_save_error_fmt: "Save failed: {0}",
    msg_imported_fmt: "Imported {0} new entries.",
    msg_import_error_fmt: "Import failed: {0}",
    msg_dict_exported: "Dictionary exported.",
    msg_export_error_fmt: "Export failed: {0}",
    msg_version_copied: "Version copied.",
    msg_repair_copied: "Repair command copied.",
    msg_repair_failed: "Repair failed.",
    msg_repair_removed: "Removed. Win+Space no longer shows the duplicate.",
    msg_close_legacy_failed: "Could not close Avro 5.6. Exit it from its tray icon.",
    msg_unexpected_error_fmt: "Something went wrong: {0}",
    msg_bangla_active: "Avro Bangla is now the session input.",
    msg_bangla_activate_failed: "Could not activate the Bangla TIP.",
    msg_english_active: "English layout is now the session input.",
    msg_english_layout_missing: "No English-family layout found.",
    footer_switches_to_english_fmt: "{0} switches to English",
    footer_switches_to_bangla_fmt: "{0} switches to Bangla",
    footer_switches_mode_fmt: "{0} switches input mode",
    dirty_one_fmt: "{0} unsaved change",
    dirty_many_fmt: "{0} unsaved changes",
    dirty_staged: "Edits stay staged until you commit.",
    entries_count_fmt: "{0} entries · user.dict",
    lang_card_header: "Settings window language",
    locale_card_header: "Where the keyboard lives",
    pg_engine_offline: "Engine not available",
    pg_engine_offline_detail: "Live conversion needs parser_capi.dll next to the app exe.",
    picker_dict_type: "Avro dictionary",
    picker_text_type: "Text",

    // Runtime repair (Windows App SDK runtime missing at startup).
    runtime_repair_title: "Windows App SDK runtime is required",
    runtime_repair_body: "The Avro settings app needs the Windows App SDK 1.8 runtime, which is not installed on this PC.\n\nInstall now downloads the official installer (about 107 MB), verifies it, installs it silently and restarts Avro.\n\nOffline? Copy the download link below and install it later.",
    runtime_install_progress: "Downloading and installing the Windows App SDK runtime…",
    runtime_download_failed: "Could not download the runtime installer. Check your internet connection, then try again.",
    runtime_hash_failed: "The downloaded installer did not match the pinned SHA-256. It was deleted and nothing was installed.",
    runtime_install_failed: "The runtime installer did not finish successfully (exit code {0}).",
    runtime_install_cancelled: "The runtime installation was cancelled.",
    runtime_installed: "The Windows App SDK runtime is installed. Avro will restart.",
    runtime_link_copied: "Download link copied to the clipboard.",
    fatal_error_title: "Avro Keyboard hit a problem",
    fatal_error_body: "Something went wrong. Try again; if it keeps happening, reinstall Avro Keyboard.",
    btn_install_now: "Install now",
    btn_copy_link: "Copy download link",
    btn_close: "Close",
};

pub static BN: Strs = Strs {
    window_title: "Avro Keyboard for Windows · সেটিংস",
    nav_home: "হোম",
    nav_typing: "টাইপিং",
    nav_dictionary: "অভিধান",
    nav_language: "ভাষা ও কীবোর্ড",
    nav_playground: "ইঞ্জিন পরীক্ষা",
    app_title: "Avro Keyboard for Windows",
    app_subtitle: "সেটিংস",
    nav_about: "সম্পর্কে",

    nav_troubleshoot: "সমস্যা সমাধান",
    troubleshoot_subtitle: "অভ্র রেজিস্টার্ড, চালু এবং বাংলা টাইপ করতে পারে কিনা যাচাই করে।",
    troubleshoot_test_typing: "টাইপিং পরীক্ষা",
    troubleshoot_copy_report: "রিপোর্ট কপি",
    troubleshoot_report_copied: "রিপোর্ট কপি হয়েছে।",
    troubleshoot_row_typing: "বাংলা টাইপিং",
    troubleshoot_row_registration: "কীবোর্ড রেজিস্ট্রেশন",
    troubleshoot_row_input_list: "কীবোর্ড তালিকা",
    troubleshoot_row_dictionary: "শব্দ ডেটাবেস",
    troubleshoot_row_user_dict: "আপনার অভিধান",
    troubleshoot_typing_not_run: "সাধারণ অ্যাপে বাংলা টাইপ হয় কিনা জানতে পরীক্ষাটি চালান।",
    troubleshoot_typing_pass_fmt: "টাইপিং পরীক্ষা পাস। প্রোব থেকে পাওয়া গেছে {0}।",
    troubleshoot_typing_fail_fmt: "টাইপিং পরীক্ষা ব্যর্থ। প্রোব বাংলার বদলে {0} দিয়েছে।",
    troubleshoot_row_host: "ব্যাকগ্রাউন্ড হোস্ট",
    troubleshoot_host_running_fmt: "AvroKeyboardHost.exe চলছে · {0}।",
    troubleshoot_host_missing: "ব্যাকগ্রাউন্ড হোস্ট চলছে না, তাই কীবোর্ড কম্পোজ করতে পারবে না।",
    troubleshoot_row_active: "সক্রিয় ইনপুট (সেশন)",
    troubleshoot_probe_missing: "এই চেক কোনো ফলাফল দেয়নি।",
    troubleshoot_active_bangla: "অভ্র সিলেক্টেড এবং বাংলা মোডে আছে।",
    troubleshoot_active_english: "অভ্র সিলেক্টেড কিন্তু ইংরেজি মোডে। বদলাতে Ctrl+F12 চাপুন।",
    troubleshoot_active_none: "একটি ইংরেজি কীবোর্ড সক্রিয় আছে।",
    troubleshoot_active_query_failed: "সক্রিয় ইনপুট জানা যায়নি।",
    troubleshoot_active_competitor: "অন্য একটি বাংলা কীবোর্ড সক্রিয় আছে।",
    troubleshoot_row_legacy: "পুরনো Avro 5.6",
    troubleshoot_row_hotkey: "মোড সুইচ (Ctrl+F12)",
    troubleshoot_hotkey_conflict: "Ctrl+F12 রেজিস্টার করা যায়নি। অন্য অ্যাপ এটি ব্যবহার করতে পারে - ভাষা ও কীবোর্ডে গিয়ে অন্য কী বেছে নিন।",
    troubleshoot_row_version: "হোস্ট ভার্সন",
    troubleshoot_version_skew_fmt: "চলমান হোস্ট {0}, ইনস্টল করা আছে {1}। আপডেট লোড করতে রিস্টার্ট করুন।",
    troubleshoot_legacy_running: "Avro 5.6-ও চলছে। দুটি ইঞ্জিন আপনার কী-স্ট্রোক নিতে প্রতিযোগিতা করে।",
    troubleshoot_row_other: "অন্য ভাষা",
    troubleshoot_other_present_fmt: "{0}-এর জন্যও অভ্র চালু, তাই Win+Space-এ এটি দুইবার দেখায়।",
    troubleshoot_footer: "টাইপিং পরীক্ষা একটি অস্থায়ী Notepad খুলে বাংলা আসছে কিনা দেখে। বাংলা সত্যিই টাইপযোগ্য কিনা প্রমাণ করতে পারে শুধু এই পরীক্ষাই।",
    troubleshoot_status_ok: "ঠিক আছে",
    troubleshoot_status_warn: "সতর্কতা",
    troubleshoot_status_fail: "ব্যর্থ",
    troubleshoot_status_unknown: "অজানা",
    troubleshoot_typing_error_fmt: "টাইপিং পরীক্ষায় ত্রুটি হয়েছে: {0}",
    troubleshoot_na_fmt: "পরীক্ষাটি চালানো যায়নি। {0}",
    troubleshoot_na_no_bangla_hkl: "কোনো বাংলা কীবোর্ড রেজিস্টার্ড নেই।",
    troubleshoot_na_no_notepad: "প্রোব অ্যাপ খোলেনি।",
    troubleshoot_na_notepad_running: "Notepad আগে থেকেই খোলা। বন্ধ করে আবার চেষ্টা করুন।",
    troubleshoot_na_foreground_refused: "অন্য একটি উইন্ডো ফোকাস ধরে রেখেছে।",
    troubleshoot_na_hkl_not_taken: "বাংলা ইনপুট মেথড সক্রিয় হয়নি।",
    troubleshoot_na_post_refused: "ভাষা পরিবর্তনের অনুরোধ গ্রহণ হয়নি।",
    troubleshoot_na_english_mode: "অভ্র ইংরেজি মোডে আছে। আগে Ctrl+F12 চাপুন।",
    troubleshoot_next_registration: "কমান্ড কপি করুন চেপে কমান্ডটি অ্যাডমিনিস্ট্রেটর হিসেবে চালান।",
    troubleshoot_next_input_list: "যোগ করতে মেরামত করুন চাপুন।",
    troubleshoot_next_dictionary: "অভ্র পুনরায় ইনস্টল করুন।",
    troubleshoot_next_user_dict: "ফোল্ডার খুলে ফাইলটি দেখুন।",
    troubleshoot_next_host: "স্টার্ট মেনু থেকে Avro Keyboard চালু করুন।",

    rerun_checks: "আবার চেক করুন",
    checks_rerun: "চেক আবার চালানো হয়েছে।",
    btn_import: "ইমপোর্ট…",
    btn_export: "এক্সপোর্ট…",

    btn_add: "যোগ করুন",
    btn_discard: "বাদ দিন",
    btn_save: "সেভ করুন",
    btn_cancel: "বাতিল",
    btn_confirm_reset: "রিসেট নিশ্চিত করুন",
    btn_reset: "রিসেট…",
    btn_change: "পরিবর্তন করুন…",
    btn_clear: "মুছে ফেলুন",
    btn_teach: "+ এই শব্দটি শেখান",
    btn_clear_history: "ইতিহাস মুছে ফেলুন",
    btn_open_playground: "ইঞ্জিন পরীক্ষা খুলুন",
    btn_open_dictionary: "অভিধান খুলুন",
    btn_open: "খুলুন",
    btn_open_folder: "ফোল্ডার খুলুন",
    btn_start_host: "হোস্ট চালু করুন",
    btn_close_legacy: "Avro 5.6 বন্ধ করুন",
    btn_switch_bangla: "বাংলায় বদলান",
    btn_restart_host: "হোস্ট রিস্টার্ট",
    btn_change_key: "কী বদলান",
    btn_avro: "Avro বাংলা",
    btn_english: "ইংরেজি",
    btn_repair: "মেরামত করুন",
    btn_switch: "স্যুইচ করুন",
    btn_copy_fix: "কমান্ড কপি করুন",
    chip_custom: "কাস্টম লেআউট",

    on: "চালু",
    off: "বন্ধ",
    theme_system: "সিস্টেম",
    theme_dark: "ডার্ক",
    theme_light: "লাইট",

    section_status: "অবস্থা",
    home_sub: "সিস্টেমের অবস্থা এবং বর্তমান ইনপুট কার্যক্রম।",
    input_live_avro_sub: "এই সেশনে ফোনেটিক বাংলা টাইপিং চালু আছে।",
    input_live_english_sub: "এই সেশনে ইংরেজি টাইপিং চালু আছে। Avro নিষ্ক্রিয় আছে।",
    health_ok_title: "ইনস্টল চেক সফল হয়েছে",
    health_ok_sub: "রেজিস্ট্রেশন, ইনপুট তালিকা ও অভিধান স্বাভাবিক আছে।",
    health_fail_one_fmt: "{0}টি চেকে সমস্যা পাওয়া গেছে",
    health_fail_many_fmt: "{0}টি চেকে সমস্যা পাওয়া গেছে",
    health_fail_sub: "নিচে চিহ্নিত সারিগুলো ঠিক করুন।",
    health_unknown_sub: "এই মেশিনে কিছু চেক চালানো যায়নি।",
    a11y_switch_input: "ইনপুট স্যুইচ করুন",
    section_display: "ডিসপ্লে",
    theme_title: "থিম",
    theme_sub: "কেবল এই সেটিংস উইন্ডোর থিম পরিবর্তন হবে।",
    section_recovery: "রিকভারি",
    current_input_title: "বর্তমান ইনপুট",
    quick_title: "পেজ",
    quick_sub: "অন্যান্য পেজে যান।",
    reset_title: "সব সেটিংস রিসেট করুন",
    reset_sub: "পূর্বনির্ধারিত সেটিংস পুনরুদ্ধার করবে। এটি আর পূর্বাবস্থায় ফেরানো যাবে না।",
    reset_armed_note: "রেজিস্ট্রির তথ্য মুছে ডিফল্ট মান পুনরুদ্ধার করবে। user.dict অপরিবর্তিত থাকবে।",
    reset_done: "সেটিংস রিসেট করা হয়েছে। চালু থাকা অ্যাপগুলোতে পরবর্তী কি-স্ট্রোকে তা কার্যকর হবে।",
    reset_failed: "রিসেট করা সম্ভব হয়নি (রেজিস্ট্রিতে লেখার অনুমতি নেই)।",
    repair_already: "কীবোর্ডটি আপনার ইনপুট তালিকায় আগেই আছে।",
    repair_added: "কীবোর্ড যুক্ত হয়েছে। Win+Space চেপে নির্বাচন করুন।",
    health_reg_hive_machine: "প্রতিটি মেশিনের জন্য (HKLM)",
    health_reg_hive_user: "বর্তমান ব্যবহারকারীর জন্য (HKCU)",
    health_reg_ok_fmt: "TIP নিবন্ধিত ({0}): {1}",
    health_reg_missing_fmt: "নিবন্ধিত DLL ফাইলটি পাওয়া যায়নি ({0}): {1}। পুনরায় ইনস্টল বা পুনঃরেজিস্টার করুন।",
    health_user_dict_unreadable_fmt: "user.dict ফাইলটি পড়া যায়নি: {0}",
    health_reg_none: "TIP নিবন্ধিত নয় (HKLM বা HKCU)।",

    dict_discarded: "বাদ দেওয়া হয়েছে।",
    dict_save_failed: "সেভ করা ব্যর্থ হয়েছে (user.dict ফাইলে লেখা যায়নি)।",
    remember_title: "নির্বাচিত শব্দ মনে রাখুন",
    remember_sub: "বেছে নেওয়া শব্দ পরের বার আগে দেখানো হবে।",
    section_entries: "শব্দতালিকা",
    ph_filter: "শব্দ খুঁজুন…",
    ph_key: "ইংরেজি শব্দ",
    ph_value: "বাংলা শব্দ",
    empty_dict: "এখনো কোনো শব্দ নেই",
    empty_filter: "ফিল্টারের সাথে কোনো শব্দ মেলেনি",
    empty_hint: "উপরে যোগ করুন, বা ফাইল ইমপোর্ট করুন।",

    section_phonetic: "ফোনেটিক টাইপিং",
    auto_title: "স্বয়ংক্রিয় সংশোধন",
    auto_sub: "শব্দ শেষে স্বয়ংক্রিয় অভিধানের ভুল সংশোধন প্রয়োগ করা হয়। ডিফল্ট চালু।",
    jonukta_title: "Shift+J দিয়ে জ় (যো + নুকতা)",
    jonukta_sub: "উদাহরণ: জ়মিন। ডিফল্ট বন্ধ।",
    pipe_title: "| কি চাপলে পিরিয়ড (.) টাইপ হবে",
    pipe_sub: "| কি চাপলে সাধারণ পিরিয়ড (.) বসবে। ডিফল্ট চালু।",
    section_suggestions: "সাজেশন",
    mode_title: "ডিফল্ট সাজেশন",
    mode_sub: "কোন সাজেশনটি প্রথমে নির্বাচিত থাকবে।",
    mode_dict: "অভিধান ডিফল্ট",
    mode_char: "অক্ষর ডিফল্ট",
    mode_only: "শুধু অক্ষর",
    preview_title: "প্রিভিউ উইন্ডো দেখান",
    preview_sub: "এটি বন্ধ থাকলে টাইপিং কেবল অক্ষরে সীমাবদ্ধ থাকবে এবং নিচের অপশনগুলো নিষ্ক্রিয় থাকবে। ডিফল্ট চালু।",
    tab_title: "সাজেশন ব্রাউজ করতে Tab কি ব্যবহার করুন",
    tab_sub: "Down Arrow কি-এর মতোই কাজ করে। ডিফল্ট চালু।",
    caret_title: "প্রিভিউ উইন্ডো ক্যারেটকে অনুসরণ করে",
    caret_sub: "ডিফল্ট চালু।",
    section_experimental: "পরীক্ষামূলক",
    smart_title: "ঘনঘন ব্যবহৃত শব্দ ও প্রসঙ্গ অনুযায়ী সাজেশন সাজান",
    smart_sub: "ঘনঘন ব্যবহৃত শব্দ শীর্ষে আনে এবং প্রসঙ্গ অনুযায়ী সাজেশনের ক্রম ঠিক করে। ডিফল্ট বন্ধ।",
    predict_title: "পরবর্তী শব্দ সাজেশন",
    predict_sub: "একটি শব্দ লেখা শেষ হলে পরবর্তী সম্ভাব্য শব্দ সাজেস্ট করবে। ডিফল্ট বন্ধ।",
    complete_title: "শব্দ অটো-কমপ্লিট",
    complete_sub: "টাইপ করা অক্ষর দিয়ে শুরু হওয়া পুরো শব্দ সাজেস্ট করা হবে। নিখুঁত মিলগুলো প্রথমে থাকবে। ডিফল্ট বন্ধ।",
    section_compat: "সামঞ্জস্যতা",
    latin_title: "টাইপ করার সময় ল্যাটিন প্রিভিউ",
    latin_sub: "যেসব অ্যাপ টাইপ করার সময় বাংলা অক্ষর সঠিকভাবে দেখাতে পারে না, সেখানে মূল ল্যাটিন অক্ষর দেখাবে। বন্ধ থাকলে (ডিফল্ট) সব জায়গায় গঠিত বাংলা দেখা যাবে।",
    saved_generic: "সেভ করা হয়েছে। চালু থাকা অ্যাপগুলোতে পরবর্তী কি-স্ট্রোকে তা কার্যকর হবে।",
    save_failed: "সেভ করা সম্ভব হয়নি (রেজিস্ট্রিতে লেখার অনুমতি নেই)।",

    section_locale: "ভাষা এন্ট্রি",
    locale_bd_sub: "Win+Space চাপলে এই লোকেলের জন্য একটি বাংলা এন্ট্রি দেখাবে।",
    locale_in_sub: "ভারতীয় বাংলা ইনপুটের জন্য।",
    section_windows: "WINDOWS সেটিং",
    perapp_title: "প্রতিটি অ্যাপ উইন্ডোর জন্য আলাদা ইনপুট পদ্ধতি",
    perapp_sub: "প্রতিটি অ্যাপের জন্য আলাদা কীবোর্ড মনে রাখা হবে। এটি একটি Windows সেটিং।",
    perapp_saved: "সেভ করা হয়েছে। সাইন-আউট করার প্রয়োজন নেই।",
    section_hotkey: "মোড-স্যুইচ হটকি",
    hotkey_title: "বাংলা ও ইংরেজি ইনপুট স্যুইচ",
    hotkey_sub: "যেকোনো অ্যাপে কাজ করবে। পরিবর্তন করতে নতুন কম্বিনেশন চাপুন।",
    capture_prompt: "নতুন কি কম্বিনেশন চাপুন। বাতিল করতে Esc চাপুন।",
    pill_title: "অ ⇄ EN মোড পিল দেখান",
    pill_sub: "টাইপিং কার্সারের পাশে ভাসমান পিল। ট্যাপ করে বাংলা/ইংরেজি পরিবর্তন করা যায়, যা টাচস্ক্রিনে বেশ সুবিধাজনক। ডিফল্ট চালু।",
    pill_apps_title: "নির্দিষ্ট অ্যাপে মোড পিল লুকান",
    pill_apps_sub: "যেসব অ্যাপে পিল লুকানো থাকবে সেগুলোর তালিকা নিচে দেওয়া আছে। কোনো অ্যাপে পিলের ওপর রাইট-ক্লিক করেও তা লুকিয়ে ফেলা যায়।",
    pill_apps_empty: "কোনো অ্যাপে লুকানো নেই।",
    pill_apps_remove: "এই অ্যাপে পিল দেখান",
    tkb_title: "ট্রে মেনুতে টাচ কীবোর্ডের অবস্থা দেখান",
    tkb_sub: "Windows টাচ কীবোর্ড খোলা থাকলে Avro ট্রে মেনুতে তা টিক চিহ্নসহ দেখাবে। ডিফল্ট বন্ধ।",
    section_app_lang: "সেটিংস উইন্ডোর ভাষা",
    applang_en_title: "English",
    applang_en_sub: "এই সেটিংস উইন্ডো ইংরেজিতে দেখানো হবে।",
    applang_bn_title: "বাংলা",
    applang_bn_sub: "এই সেটিংস উইন্ডো বাংলায় দেখানো হবে।",
    lang_saved: "সেভ করা হয়েছে।",
    section_startup: "স্টার্টআপ",
    startup_title: "লগইনে Avro Keyboard চালু করুন",
    startup_sub: "পিসিতে সাইন-ইন করার পর থেকেই ট্রে আইকন ও হটকি কার্যকর থাকবে।",

    section_playground: "ইঞ্জিন পরীক্ষা",
    ph_playground: "রোমান অক্ষর লিখুন…",
    pg_output: "ফলাফল",
    pg_candidates: "সাজেশন",
    pg_none: "উপরে লিখুন।",
    pg_note_db: "Database.db3 নেই। শুধু অক্ষর দেখানো হবে।",
    recent_title: "সাম্প্রতিক",
    recent_empty_title: "এখনো কিছু নেই",
    recent_empty_sub: "এখানে লেখা শব্দগুলো নতুন থেকে পুরনো ক্রমে দেখা যাবে।",

    import_cancelled: "ইমপোর্ট বাতিল করা হয়েছে।",
    export_cancelled: "এক্সপোর্ট বাতিল করা হয়েছে।",
    selfheal_added: "কীবোর্ড ইনপুট তালিকায় যুক্ত হয়েছে। Win+Space চেপে নির্বাচন করুন।",

    footer_active: "Avro সক্রিয়",
    english: "ইংরেজি",

    about_updates_desc: "নতুন Avro সংস্করণের জন্য GitHub-এ চেক করা হয়। নতুন সংস্করণ পাওয়া গেলে ট্রে-তে বিজ্ঞপ্তি দেখানো হবে।",
    about_helper: "ইংরেজি অক্ষরে টাইপ করলে Avro Keyboard ফোনেটিকভাবে বাংলা লেখে। ক্লাসিক Avro Keyboard-এর Rust পোর্ট।",
    about_auto_checks_header: "স্বয়ংক্রিয় চেক",
    about_auto_title: "স্বয়ংক্রিয় আপডেট চেক",
    about_auto_sub: "প্রতিদিন প্রায় একবার GitHub-এ নতুন Avro সংস্করণের জন্য চেক করে: প্রতি ২৪ ঘণ্টা পর (সর্বোচ্চ ২ ঘণ্টা পর্যন্ত বিলম্ব হতে পারে)। ব্যর্থ হলে ১ ঘণ্টা, ৬ ঘণ্টা এবং ২৪ ঘণ্টা পর আবার চেষ্টা করে। বন্ধ করলে স্বয়ংক্রিয় চেক বন্ধ থাকবে।",
    about_version_prefix: "সংস্করণ ",
    about_version_base_suffix: " (বেস)",
    about_last_check: "সর্বশেষ চেক: ",
    about_check_requested: "চেকের অনুরোধ পাঠানো হয়েছে। কাজ শেষ হলে ট্রে থেকে বিজ্ঞপ্তি পাবেন।",
    about_host_not_running: "Avro Keyboard হোস্ট চালু নেই। ইনস্টল ফোল্ডার থেকে AvroKeyboardHost.exe চালু করে আবার চেষ্টা করুন।",
    about_update_save_failed: "আপডেট সেটিং সেভ করা যায়নি। রেজিস্ট্রিতে লেখার অনুমতি আছে কি না তা পরীক্ষা করে আবার চেষ্টা করুন।",
    msg_saved: "সেভ করা হয়েছে।",
    msg_setting_save_failed: "সেটিং সেভ করা যায়নি।",
    msg_perapp_failed: "Windows-এর সেটিং পরিবর্তন করা যায়নি।",
    msg_startup_failed: "Windows স্টার্টআপ সেটিং পরিবর্তন করা যায়নি।",
    msg_hotkey_key_invalid: "হটকি হিসেবে কেবল অক্ষর, সংখ্যা এবং F1–F24 ব্যবহার করা যাবে।",
    msg_hotkey_needs_modifier: "Ctrl, Alt বা Shift যোগ করুন। মডিফায়ার ছাড়া অক্ষর বা সংখ্যা টাইপ করা যাবে না।",
    msg_hotkey_saved: "হটকি সেভ হয়েছে। এখনই কার্যকর হবে।",
    hotkey_bare_title: "শুধু {0} ব্যবহার করবেন?",
    hotkey_bare_body: "Avro চলার সময় Ctrl, Alt বা Shift ছাড়া শুধু {0} চাপলে Avro সব জায়গায় এই কী-টি ধরে নেবে। ব্রাউজারের শর্টকাট, এডিটর ও গেম এই কীটি আর পাবে না। অন্য কোনো অ্যাপ আগে থেকে এটি ব্যবহার করে থাকলে এটি কাজও করবে না। তবুও কি ব্যবহার করবেন?",
    hotkey_bare_use: "ব্যবহার করুন",
    msg_hotkey_register_failed: "সেভ হয়েছে, কিন্তু অন্য অ্যাপ সম্ভবত এই হটকি ব্যবহার করায় এটি চালু হয়নি।",
    msg_locale_entry_fmt: "ভাষা এন্ট্রি: {0}।",
    msg_dict_key_value_required: "ইংরেজি শব্দ এবং বাংলা মান দুটোই প্রয়োজন।",
    msg_dict_saved: "অভিধান সেভ করা হয়েছে।",
    msg_save_error_fmt: "সেভ করা সম্ভব হয়নি: {0}",
    msg_imported_fmt: "{0}টি নতুন এন্ট্রি ইমপোর্ট করা হয়েছে।",
    msg_import_error_fmt: "ইমপোর্ট করা সম্ভব হয়নি: {0}",
    msg_dict_exported: "অভিধান এক্সপোর্ট করা হয়েছে।",
    msg_export_error_fmt: "এক্সপোর্ট করা সম্ভব হয়নি: {0}",
    msg_version_copied: "সংস্করণ তথ্য কপি করা হয়েছে।",
    msg_repair_copied: "মেরামত কমান্ড কপি করা হয়েছে।",
    msg_repair_failed: "মেরামত করা সম্ভব হয়নি।",
    msg_repair_removed: "সরানো হয়েছে। Win+Space-এ আর ডুপ্লিকেট দেখাবে না।",
    msg_close_legacy_failed: "Avro 5.6 বন্ধ করা যায়নি। ট্রে আইকন থেকে বন্ধ করুন।",
    msg_unexpected_error_fmt: "একটি অপ্রত্যাশিত সমস্যা হয়েছে: {0}",
    msg_bangla_active: "Avro Bangla এখন এই সেশনের ইনপুট।",
    msg_bangla_activate_failed: "অভ্র TIP চালু করা যায়নি।",
    msg_english_active: "ইংরেজি লেআউট এখন এই সেশনের ইনপুট।",
    msg_english_layout_missing: "কোনো ইংরেজি লেআউট পাওয়া যায়নি।",
    footer_switches_to_english_fmt: "{0} চাপলে ইংরেজিতে যাবে",
    footer_switches_to_bangla_fmt: "{0} চাপলে বাংলায় যাবে",
    footer_switches_mode_fmt: "{0} চাপলে মোড বদলাবে",
    dirty_one_fmt: "{0}টি অসংরক্ষিত পরিবর্তন",
    dirty_many_fmt: "{0}টি অসংরক্ষিত পরিবর্তন",
    dirty_staged: "সেভ না করা পর্যন্ত পরিবর্তনগুলো সাময়িকভাবে জমা থাকবে।",
    entries_count_fmt: "{0}টি শব্দ · user.dict",
    lang_card_header: "সেটিংস উইন্ডোর ভাষা",
    locale_card_header: "ইনপুট ভাষার অবস্থান",
    pg_engine_offline: "ইঞ্জিন উপলব্ধ নেই",
    pg_engine_offline_detail: "সরাসরি রূপান্তরের জন্য অ্যাপের exe-এর পাশে parser_capi.dll লাগবে।",
    picker_dict_type: "Avro অভিধান",
    picker_text_type: "টেক্সট",

    // Runtime repair (Windows App SDK runtime missing at startup).
    runtime_repair_title: "Windows App SDK রানটাইম প্রয়োজন",
    runtime_repair_body: "Avro সেটিংস অ্যাপের জন্য Windows App SDK 1.8 রানটাইম দরকার, যা এই পিসিতে ইনস্টল করা নেই।\n\n“এখনই ইনস্টল করুন” অফিসিয়াল ইনস্টলারটি (প্রায় ১০৭ MB) ডাউনলোড করে, যাচাই করে, নীরবে ইনস্টল করে এবং Avro পুনরায় চালু করে।\n\nইন্টারনেট নেই? নিচের ডাউনলোড লিংকটি কপি করে পরে ইনস্টল করুন।",
    runtime_install_progress: "Windows App SDK রানটাইম ডাউনলোড ও ইনস্টল হচ্ছে…",
    runtime_download_failed: "রানটাইম ইনস্টলার ডাউনলোড করা যায়নি। ইন্টারনেট সংযোগ পরীক্ষা করে আবার চেষ্টা করুন।",
    runtime_hash_failed: "ডাউনলোড করা ইনস্টলারটির SHA-256 মেলেনি। ফাইলটি মুছে ফেলা হয়েছে এবং কিছুই ইনস্টল করা হয়নি।",
    runtime_install_failed: "রানটাইম ইনস্টলেশন সম্পূর্ণ হয়নি (এক্সিট কোড {0})।",
    runtime_install_cancelled: "রানটাইম ইনস্টলেশন বাতিল করা হয়েছে।",
    runtime_installed: "Windows App SDK রানটাইম ইনস্টল করা হয়েছে। Avro পুনরায় চালু হবে।",
    runtime_link_copied: "ডাউনলোড লিংক ক্লিপবোর্ডে কপি করা হয়েছে।",
    fatal_error_title: "Avro Keyboard-এ সমস্যা হয়েছে",
    fatal_error_body: "সমস্যা দেখা দিয়েছে। আবার চেষ্টা করুন; সমাধান না হলে Avro Keyboard পুনরায় ইনস্টল করুন।",
    btn_install_now: "এখনই ইনস্টল করুন",
    btn_copy_link: "ডাউনলোড লিংক কপি করুন",
    btn_close: "বন্ধ করুন",
};

/// The string table for a UI language.
pub fn get(lang: Lang) -> &'static Strs {
    match lang {
        Lang::En => &EN,
        Lang::Bn => &BN,
    }
}

/// Parameterized strings (counts, quoted words, paths) — an extension trait
/// because `Lang` lives in the backend crate and Rust forbids inherent
/// impls on foreign types. Import `LangText` wherever these are called.
pub trait LangText {
    fn count(self, n: usize) -> String;
    fn unsaved_changes(self, n: usize) -> String;
    fn dict_saved(self, n: usize) -> String;
    fn entries_header(self, n: usize) -> String;
    fn per_app_nav(self, on: bool) -> String;
    fn chip_autocorrect(self, on: bool) -> String;
    fn hotkey_set(self, combo: &str) -> String;
    fn locale_saved(self, tag: &str) -> String;
    fn teach(self, w: &str) -> String;
    fn copied(self, cmd: &str) -> String;
    fn imported(self, n: usize, added: usize, updated: usize) -> String;
    fn exported(self, n: usize, path: &std::path::Path) -> String;
    fn import_failed(self, e: &str) -> String;
    fn export_failed(self, e: &str) -> String;
    fn repair_failed(self, m: &str) -> String;
    fn selfheal_failed(self, m: &str) -> String;
    fn footer_hint(self, combo: &str) -> String;
}

impl LangText for Lang {
    /// Thousands-grouped count in UI numerals ("1,248" / "১,২৪৮").
    fn count(self, n: usize) -> String {
        self.digits(&crate::state::pretty_count(n))
    }

    /// Dictionary dirty bar: "N unsaved change(s)".
    fn unsaved_changes(self, n: usize) -> String {
        match self {
            Lang::En => format!(
                "{n} unsaved {}",
                if n == 1 { "change" } else { "changes" }
            ),
            Lang::Bn => format!("{}টি অসংরক্ষিত পরিবর্তন", self.count(n)),
        }
    }

    /// Dictionary Save status.
    fn dict_saved(self, n: usize) -> String {
        match self {
            Lang::En => format!("Saved {n} entries."),
            Lang::Bn => format!(
                "{}টি শব্দ সেভ হয়েছে। খোলা অ্যাপগুলো পরের কি-স্ট্রোকে নতুন তালিকা পাবে।",
                self.count(n)
            ),
        }
    }

    /// Dictionary header count: "N entries · user.dict".
    fn entries_header(self, n: usize) -> String {
        match self {
            Lang::En => format!("{} entries · user.dict", self.count(n)),
            Lang::Bn => format!("{}টি শব্দ · user.dict", self.count(n)),
        }
    }

    /// Home quick-action row: "Per-app input: On".
    fn per_app_nav(self, on: bool) -> String {
        let s = get(self);
        match self {
            Lang::En => format!("Per-app input: {}", if on { s.on } else { s.off }),
            Lang::Bn => format!("প্রতি-অ্যাপ ইনপুট: {}", if on { s.on } else { s.off }),
        }
    }

    /// Playground header chip: "Auto-correction: On".
    fn chip_autocorrect(self, on: bool) -> String {
        let s = get(self);
        match self {
            Lang::En => format!("Auto-correction: {}", if on { s.on } else { s.off }),
            Lang::Bn => format!("অটো-সংশোধন: {}", if on { s.on } else { s.off }),
        }
    }

    /// Hotkey capture result.
    fn hotkey_set(self, combo: &str) -> String {
        match self {
            Lang::En => format!("Hotkey: {combo}."),
            Lang::Bn => format!("হটকি এখন {combo} — সাথে সাথে কাজ করে।"),
        }
    }

    /// Locale pick status.
    fn locale_saved(self, tag: &str) -> String {
        match self {
            Lang::En => format!("Saved. Keyboard is under {tag}."),
            Lang::Bn => format!("সেভ হয়েছে — কীবোর্ড এখন {tag}-এর নিচে।"),
        }
    }

    /// Playground Teach-this-word handoff.
    fn teach(self, w: &str) -> String {
        match self {
            Lang::En => format!("Teach “{w}”: type the Bangla form, press Add, then Save."),
            Lang::Bn => format!("“{w}” শেখান: বাংলা রূপটি লিখে Add, তারপর Save চাপুন।"),
        }
    }

    /// Clipboard-repair status.
    fn copied(self, cmd: &str) -> String {
        match self {
            Lang::En => format!("Copied. Run in an admin console: {cmd}"),
            Lang::Bn => format!("কপি হয়েছে — অ্যাডমিন কনসোলে চালান: {cmd}"),
        }
    }

    /// Import/export outcomes.
    fn imported(self, n: usize, added: usize, updated: usize) -> String {
        match self {
            Lang::En => format!(
                "Imported {n} entries ({added} new, {updated} updated). Press Save."
            ),
            Lang::Bn => format!(
                "{}টি এন্ট্রি ইমপোর্ট হয়েছে ({}টি নতুন, {}টি আপডেট)। প্রয়োগ করতে Save চাপুন।",
                self.count(n),
                self.count(added),
                self.count(updated)
            ),
        }
    }

    fn exported(self, n: usize, path: &std::path::Path) -> String {
        match self {
            Lang::En => format!("Exported {n} entries to {}.", path.display()),
            Lang::Bn => format!("{}টি এন্ট্রি {}-এ এক্সপোর্ট হয়েছে।", self.count(n), path.display()),
        }
    }

    fn import_failed(self, e: &str) -> String {
        match self {
            Lang::En => format!("Import failed. {e}"),
            Lang::Bn => format!("ইমপোর্ট ব্যর্থ: {e}"),
        }
    }

    fn export_failed(self, e: &str) -> String {
        match self {
            Lang::En => format!("Export failed. {e}"),
            Lang::Bn => format!("এক্সপোর্ট ব্যর্থ: {e}"),
        }
    }

    fn repair_failed(self, m: &str) -> String {
        match self {
            Lang::En => format!("Repair failed. {m}"),
            Lang::Bn => format!("মেরামত ব্যর্থ: {m}"),
        }
    }

    fn selfheal_failed(self, m: &str) -> String {
        match self {
            Lang::En => format!("Could not add keyboard. {m}"),
            Lang::Bn => format!("কীবোর্ড যোগ করা যায়নি: {m}"),
        }
    }

    /// Pane footer hint: "{combo} to switch".
    fn footer_hint(self, combo: &str) -> String {
        match self {
            Lang::En => format!("{combo} to switch"),
            Lang::Bn => format!("স্যুইচ করতে {combo}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_tables_cover_the_same_fields() {
        // Compile-time by construction; spot-check a few pairs so a
        // copy-paste across tables would have to be deliberate.
        assert_eq!(EN.nav_home, "Home");
        assert_eq!(BN.nav_home, "হোম");
        assert_eq!(BN.mode_dict, "অভিধান-প্রথম");
        assert_eq!(EN.mode_dict, "Dictionary default");
    }

    #[test]
    fn counts_render_bengali_numerals_in_bangla() {
        assert_eq!(Lang::En.count(1248), "1,248");
        assert_eq!(Lang::Bn.count(1248), "১,২৪৮");
        assert_eq!(Lang::Bn.unsaved_changes(1), "১টি অসংরক্ষিত পরিবর্তন");
        assert_eq!(Lang::En.unsaved_changes(1), "1 unsaved change");
        assert_eq!(Lang::En.unsaved_changes(3), "3 unsaved changes");
    }

    #[test]
    fn app_language_options_name_themselves() {
        // Each option's TITLE is in its own language in both tables.
        assert_eq!(EN.applang_en_title, "English");
        assert_eq!(BN.applang_en_title, "English");
        assert_eq!(EN.applang_bn_title, "বাংলা");
        assert_eq!(BN.applang_bn_title, "বাংলা");
    }
}

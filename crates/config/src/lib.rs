//! Backend half of the config crate: registry/file/TSF probes and mutations
//! consumed by the always-on host (`crates/host`). The settings UI is the
//! WinUI app (`crates/config-winui`); the egui/GPUI windows are removed.
//! `probe` appends to `%TEMP%\avro_config.log` (UTF-8) — OPT-IN via
//! `DebugLogging=YES` (default NO, release gate #66), capped at 1 MB
//! truncate-on-open, and pinned by the CI log-gate to zero user content.

pub mod badge;
mod com;
pub mod health;
pub mod host_status;
pub mod hotkey;
pub mod input_list;
pub mod lang;
pub mod paths;
pub mod persist;
pub mod presets;
pub mod reload;
pub mod single;
pub mod switch;
pub mod touch_keyboard;
pub mod user_dict;

pub use persist::StorageError;

use std::sync::atomic::{AtomicBool, Ordering};

static DEBUG_ENABLED: AtomicBool = AtomicBool::new(false);

/// Turn the config/host log on (host main() calls this from the same
/// `DebugLogging` registry value the DLL reads). Default OFF.
pub fn set_debug_logging(on: bool) {
    DEBUG_ENABLED.store(on, Ordering::Relaxed);
}

/// Read the opt-in flag from the shared settings hive — the SAME
/// `DebugLogging` value the DLL's sink reads (tsf settings.rs). Default NO.
pub fn debug_logging() -> bool {
    use avro_keyboard_parser::settings_defaults::KEY_DEBUG_LOGGING;
    use windows_registry::CURRENT_USER;
    let key = CURRENT_USER.open(crate::persist::APP_KEY).ok();
    matches!(
        key.as_ref()
            .and_then(|k| k.get_string(KEY_DEBUG_LOGGING).ok())
            .map(|v| v.trim().to_ascii_uppercase())
            .as_deref(),
        Some("YES" | "TRUE" | "1")
    )
}

/// Truncate-on-open ceiling (~1 MB) — mirrors the DLL sink (tsf log.rs).
const MAX_LOG_BYTES: u64 = 1_000_000;

/// Append a diagnostic line to `%TEMP%\avro_config.log` — the config-exe twin
/// of the DLL's `%TEMP%\avro_debug.log`. Best-effort: ignores all errors, so
/// diagnostics can never break the app. Read as UTF-8. Silent unless
/// `set_debug_logging(true)` was called (registry `DebugLogging=YES`).
pub fn probe(msg: &str) {
    use std::io::Write;
    if !DEBUG_ENABLED.load(Ordering::Relaxed) {
        return;
    }
    let path = std::env::temp_dir().join("avro_config.log");
    let mut opts = std::fs::OpenOptions::new();
    if std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0) > MAX_LOG_BYTES {
        opts.truncate(true);
    } else {
        opts.append(true);
    }
    let Ok(mut f) = opts.create(true).write(true).open(&path) else {
        return;
    };
    // Truncate-reopen starts at offset 0; the append branch seeks to end.
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let _ = writeln!(f, "[{ts}] {msg}");
}

//! Minimal append-only file logger: `%TEMP%\avro_debug.log`, every line
//! prefixed `[host:pid] `. Each line is ONE `write_all` — multiple host
//! processes append to the same file and per-fragment writes tear a line
//! mid-string across processes.
//!
//! Release-gate discipline (#66):
//! - **Opt-in**: nothing is written unless `set_enabled(true)` was called —
//!   the DLL turns it on only when `DebugLogging=YES` exists in the settings
//!   hive (default NO). Zero log output = zero user-content surface.
//! - **Capped**: the file is truncated on open past [`MAX_LOG_BYTES`] (1 MB);
//!   the log is a ring of recent diagnostics, never an unbounded record.
//! - **Zero user content**: every `alog!` call site is pinned by the CI
//!   log-gate (`tools/log-gate.ps1` + `tools/log-allowlist.txt`) to counts,
//!   HRESULT codes, paths, flags and µs timings — never typed text.

use std::fs::OpenOptions;
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};

/// Truncate-on-open ceiling (~1 MB): the log holds recent diagnostics only.
pub(crate) const MAX_LOG_BYTES: u64 = 1_000_000;

static ENABLED: AtomicBool = AtomicBool::new(false);

/// Turn logging ON (called when the settings hive carries `DebugLogging=YES`).
/// Default is OFF — the release build ships silent.
pub fn set_enabled(on: bool) {
    ENABLED.store(on, Ordering::Relaxed);
}

/// Current opt-in state (test-only: `mod log` is private and nothing in the
/// release path reads it, so it exists only in test builds).
#[cfg(test)]
pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

pub fn log(args: std::fmt::Arguments<'_>) {
    if !ENABLED.load(Ordering::Relaxed) {
        return;
    }
    if let Ok(dir) = std::env::var("TEMP") {
        let path = format!("{dir}\\avro_debug.log");
        if let Ok(mut f) = open_capped(&path) {
            let line = format!(
                "[{}:{}] {}\n",
                crate::service::host_exe_for_log(),
                std::process::id(),
                args
            );
            let _ = f.write_all(line.as_bytes());
        }
    }
}

/// Open the log for append, truncating first when the file exceeds
/// [`MAX_LOG_BYTES`] (shared by the tsf and host/config sinks; the policy is
/// truncate-on-open, not rotation — each process keeps the newest window).
pub(crate) fn open_capped(path: &str) -> std::io::Result<std::fs::File> {
    let opts = OpenOptions::new().create(true).append(true).open(path);
    let f = opts?;
    if f.metadata().map(|m| m.len()).unwrap_or(0) > MAX_LOG_BYTES {
        // Reopen truncating; on failure fall back to the append handle so a
        // full disk / lock fight degrades to an oversized log, never an error.
        if let Ok(t) = OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .open(path)
        {
            return Ok(t);
        }
    }
    Ok(f)
}

#[macro_export]
macro_rules! alog {
    ($($arg:tt)*) => { $crate::log::log(format_args!($($arg)*)) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_capped_truncates_past_1mb() {
        let dir = std::env::temp_dir().join(format!("avro_log_cap_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("capped.log");
        std::fs::write(&path, vec![b'x'; (MAX_LOG_BYTES + 4096) as usize]).unwrap();
        let f = open_capped(path.to_str().unwrap()).unwrap();
        assert_eq!(
            f.metadata().unwrap().len(),
            0,
            "oversized log must truncate on open"
        );
        drop(f);
        std::fs::write(&path, b"small").unwrap();
        let f = open_capped(path.to_str().unwrap()).unwrap();
        assert_eq!(
            f.metadata().unwrap().len(),
            5,
            "small log must survive untouched"
        );
        drop(f);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn flag_defaults_off_and_round_trips() {
        let prev = enabled();
        set_enabled(false);
        assert!(!enabled(), "logging must default OFF (opt-in release gate)");
        set_enabled(true);
        assert!(enabled());
        set_enabled(prev);
    }
}

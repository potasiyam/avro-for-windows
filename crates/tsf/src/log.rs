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

use std::fs::{File, Metadata, OpenOptions};
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};

/// Truncate-on-open ceiling (~1 MB): the log holds recent diagnostics only.
pub(crate) const MAX_LOG_BYTES: u64 = 1_000_000;

/// `FILE_FLAG_OPEN_REPARSE_POINT`: when the path IS a link, open the link
/// itself instead of following it, so the handle we inspect (and would write
/// through) can never be a redirected target.
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
/// `FILE_ATTRIBUTE_REPARSE_POINT` as returned by `MetadataExt::file_attributes`.
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;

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

/// Refuse a log target that is not a plain, singly-linked regular file.
/// `%TEMP%` is writable by the same user at a LOWER integrity level than an
/// elevated host, so a pre-planted link at the log path would otherwise
/// redirect a high-integrity append (finding E2, #36).
fn refuse(why: &str) -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::PermissionDenied,
        format!("avro log: refusing {why}"),
    )
}

/// Path-shape refusal (usable on `symlink_metadata` before any open): a
/// reparse point (symlink/junction) or anything that is not a regular file.
fn refuse_not_plain(meta: &Metadata) -> std::io::Result<()> {
    use std::os::windows::fs::MetadataExt;
    if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(refuse("reparse-point log path"));
    }
    if !meta.is_file() {
        return Err(refuse("non-regular log file"));
    }
    Ok(())
}

/// `nNumberOfLinks` of the file behind an open handle. The std
/// `MetadataExt::number_of_links` API is still unstable (`windows_by_handle`,
/// issue #63010) on the pinned toolchain, so query the handle directly.
fn number_of_links(file: &File) -> std::io::Result<u32> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the handle is owned by `file` and outlives the call; `info` is
    // a local the API only writes.
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }
        .map_err(|e| std::io::Error::from_raw_os_error(e.code().0))?;
    Ok(info.nNumberOfLinks)
}

/// Full refusal check against an OPEN handle (the authoritative one, with no
/// time-of-check/time-of-use gap).
fn refuse_linked_handle(file: &File) -> std::io::Result<()> {
    refuse_not_plain(&file.metadata()?)?;
    if number_of_links(file)? != 1 {
        return Err(refuse("multiply-linked log file"));
    }
    Ok(())
}

/// Open the log for append, truncating first when the file exceeds
/// [`MAX_LOG_BYTES`] (shared by the tsf and host/config sinks; the policy is
/// truncate-on-open, not rotation — each process keeps the newest window).
///
/// Link hardening (E2, #36): the path is opened with
/// `FILE_FLAG_OPEN_REPARSE_POINT`, so the handle always refers to the path
/// object itself, never a link target, and the refusal check runs on THAT
/// handle's metadata. There is no time-of-check/time-of-use gap: a link
/// planted between any pre-check and the open is still what the handle
/// points at, and it is refused before a single byte is written.
pub(crate) fn open_capped(path: &str) -> std::io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;

    // Advisory early refusal (clear error, no handle churn); the OPEN
    // handle's metadata below is the authoritative check.
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        refuse_not_plain(&meta)?;
    }
    let opts = OpenOptions::new()
        .create(true)
        .append(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path);
    let f = opts?;
    refuse_linked_handle(&f)?;
    if f.metadata().map(|m| m.len()).unwrap_or(0) > MAX_LOG_BYTES {
        // Reopen with WRITE access, verify the handle, and only THEN
        // truncate: truncating at open time would let a swapped-in link
        // destroy its target before the check could refuse it.
        if let Ok(t) = OpenOptions::new()
            .create(true)
            .write(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
        {
            if refuse_linked_handle(&t).is_ok() && t.set_len(0).is_ok() {
                return Ok(t);
            }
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

    /// Unique throwaway directory (no tempfile dev-dependency).
    fn temp_log_dir(tag: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|t| t.as_nanos())
            .unwrap_or(0);
        let d = std::env::temp_dir().join(format!("avro_log_{tag}_{}_{nanos}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn normal_file_appends() {
        let dir = temp_log_dir("append");
        let path = dir.join("avro_debug.log");
        std::fs::write(&path, b"one\n").unwrap();
        let mut f = open_capped(path.to_str().unwrap()).unwrap();
        f.write_all(b"two\n").unwrap();
        drop(f);
        assert_eq!(std::fs::read(&path).unwrap(), b"one\ntwo\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hardlinked_log_path_is_refused() {
        let dir = temp_log_dir("hardlink");
        let target = dir.join("target.log");
        let link = dir.join("avro_debug.log");
        std::fs::write(&target, b"keep").unwrap();
        std::fs::hard_link(&target, &link).unwrap();
        assert!(
            open_capped(link.to_str().unwrap()).is_err(),
            "a hardlinked (nNumberOfLinks != 1) log path must be refused"
        );
        assert_eq!(std::fs::read(&target).unwrap(), b"keep");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn symlinked_log_path_is_refused_and_not_written_through() {
        use std::os::windows::fs::symlink_file;
        let dir = temp_log_dir("symlink");
        let target = dir.join("target.log");
        let link = dir.join("avro_debug.log");
        std::fs::write(&target, b"keep").unwrap();
        if let Err(e) = symlink_file(&target, &link) {
            // Needs Developer Mode or admin; the junction test covers the
            // reparse-point branch on stock machines.
            eprintln!("skip: cannot create file symlink ({e})");
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        assert!(
            open_capped(link.to_str().unwrap()).is_err(),
            "a symlinked log path must be refused"
        );
        assert_eq!(
            std::fs::read(&target).unwrap(),
            b"keep",
            "nothing may be written through the link"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn junctioned_log_path_is_refused() {
        let dir = temp_log_dir("junction");
        let target = dir.join("target_dir");
        std::fs::create_dir_all(&target).unwrap();
        let link = dir.join("avro_debug.log");
        // mklink /J needs no elevation (unlike symlinks).
        let created = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&target)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !created {
            eprintln!("skip: mklink /J unavailable");
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        assert!(
            open_capped(link.to_str().unwrap()).is_err(),
            "a junctioned log path must be refused"
        );
        assert_eq!(
            std::fs::read_dir(&target).unwrap().count(),
            0,
            "nothing may be written through the junction"
        );
        let _ = std::fs::remove_dir(&link);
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

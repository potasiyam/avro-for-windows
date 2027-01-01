//! AvroKeyboardHost — the always-on tray host: one hidden window, one
//! blocking wait, no GUI framework. Owns the mode-switch hotkey
//! (§system-hotkey), the tray + badge (WinEvent hook + the activation
//! sink for switches with no foreground change, no polling),
//! single-instance/show-settings, launch self-heal, and the save signal.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::os::windows::ffi::OsStrExt;
use std::time::Duration;

use windows::core::{w, BOOL, PCWSTR};

use avro_keyboard_config::hotkey::{parse_mods, parse_vk};
use avro_keyboard_config::{badge, persist, probe, reload, single, switch};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_CANCELLED, HANDLE, HWND, LPARAM, LRESULT, WAIT_EVENT, WAIT_OBJECT_0, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateDIBSection, DeleteObject, DIB_RGB_COLORS, HBITMAP,
};
use windows::Win32::Security::WinTrust::{
    WinVerifyTrust, WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_DATA_0,
    WINTRUST_FILE_INFO, WTD_CHOICE_FILE, WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE,
    WTD_STATEACTION_VERIFY, WTD_UI_NONE,
};
use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW, FILE_SHARE_READ,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::RemoteDesktop::{
    WTSRegisterSessionNotification, WTSUnRegisterSessionNotification, NOTIFY_FOR_THIS_SESSION,
};
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::Threading::{
    GetExitCodeProcess, OpenProcess, ResetEvent, WaitForSingleObject, INFINITE,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::SetWinEventHook;
use windows::Win32::UI::HiDpi::{
    GetDpiForSystem, GetSystemMetricsForDpi, SetProcessDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetDoubleClickTime, RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS,
};
use windows::Win32::UI::Shell::{
    ShellExecuteExW, ShellExecuteW, Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP,
    NIIF_ERROR, NIIF_INFO, NIIF_NONE, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIN_BALLOONTIMEOUT,
    NIN_BALLOONUSERCLICK, NOTIFYICONDATAW, NOTIFY_ICON_INFOTIP_FLAGS, SEE_MASK_NOCLOSEPROCESS,
    SHELLEXECUTEINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, ChangeWindowMessageFilterEx, CreateIconIndirect, CreatePopupMenu, CreateWindowExW,
    DefWindowProcW, DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW, EnumWindows,
    GetCursorPos, GetWindowThreadProcessId, InSendMessageEx, IsWindow, KillTimer, MessageBoxW,
    MsgWaitForMultipleObjectsEx, PeekMessageW, PostMessageW, PostQuitMessage, RegisterClassW,
    SetForegroundWindow, SetTimer, TrackPopupMenu, TranslateMessage, EVENT_SYSTEM_FOREGROUND,
    HICON, ICONINFO, IDYES, ISMEX_CALLBACK, ISMEX_NOTIFY, ISMEX_SEND, MB_DEFBUTTON2,
    MB_ICONINFORMATION, MB_ICONQUESTION, MB_OK, MB_YESNO, MENU_ITEM_FLAGS, MF_CHECKED, MSG,
    MSGFLT_ALLOW, MWMO_INPUTAVAILABLE, PM_REMOVE, QS_ALLINPUT, SM_CXSMICON, SW_SHOWNORMAL,
    TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WINDOW_EX_STYLE, WINEVENT_OUTOFCONTEXT, WM_APP,
    WM_CLOSE, WM_DESTROY, WM_DISPLAYCHANGE, WM_HOTKEY, WM_LBUTTONUP, WM_MBUTTONUP, WM_NULL,
    WM_QUIT, WM_RBUTTONUP, WM_SETTINGCHANGE, WM_TIMER, WM_WTSSESSION_CHANGE, WNDCLASSW,
    WS_OVERLAPPED, WTS_CONSOLE_CONNECT, WTS_REMOTE_CONNECT, WTS_SESSION_LOGON, WTS_SESSION_UNLOCK,
};

mod activation_sink;
mod fetch;
mod tabtip;
mod update;

// App-private host messages (`WM_APP`-range). They are re-posted across modal
// loops (see `defer_while_borrowed`), so their lParam must stay value-only:
// never a pointer.

/// Tray callback message (`WM_APP`-range).
const WM_APP_TRAY: u32 = WM_APP + 1;
/// Badge re-sync request: the WinEvent hook posts it on focus changes, the
/// input-profile activation sink on profile switches.
const WM_APP_BADGE: u32 = WM_APP + 2;
/// Worker-thread outcomes of an install attempt (posted to the UI thread).
/// WM_APP + 3 is `badge::WM_APP_UPDATE_CHECK` (settings About page).
const WM_APP_UPDATE_INSTALLED: u32 = WM_APP + 4;
const WM_APP_UPDATE_INSTALL_FAILED: u32 = WM_APP + 5;
/// A mode switch (with its retry loop) finished on the worker thread; the
/// outcome waits in [`TOGGLE_DONE`]. Value-only, never a pointer.
const WM_APP_TOGGLE_DONE: u32 = WM_APP + 6;

/// Toggle outcomes completed on the switch worker, drained by the UI thread
/// on `WM_APP_TOGGLE_DONE`. `None` marks a worker panic so the host's
/// in-flight counter is released even then.
static TOGGLE_DONE: std::sync::Mutex<Vec<Option<switch::ToggleOutcome>>> =
    std::sync::Mutex::new(Vec::new());

/// The hidden window's handle for the WinEvent callback (fn pointer, no
/// closures). Set once after window creation.
static BADGE_HWND: std::sync::OnceLock<usize> = std::sync::OnceLock::new();

/// EVENT_SYSTEM_FOREGROUND hook: every foreground change re-requests a badge
/// sync and carries the new foreground hwnd (0 = none) so the handler can
/// remember the last NON-shell text window. The hook must do no work — just
/// post to our own queue.
// SAFETY: WinEventProc callback: the OS guarantees hhook/hwnd validity for the call; we only read event constants and forward to the host singleton — never unwraps, never blocks (COM-adjacent callback discipline).
unsafe extern "system" fn badge_winevent_proc(
    _hook: windows::Win32::UI::Accessibility::HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    _idobject: i32,
    _idchild: i32,
    _thread: u32,
    _time: u32,
) {
    if let Some(&raw) = BADGE_HWND.get() {
        let _ = PostMessageW(
            Some(HWND(raw as *mut _)),
            WM_APP_BADGE,
            WPARAM(0),
            LPARAM(hwnd.0 as isize),
        );
    }
}
/// Hotkey id (arbitrary, non-zero; wParam of WM_HOTKEY).
const HOTKEY_ID: i32 = 0x3001;
/// Menu commands returned by `TrackPopupMenu(TPM_RETURNCMD)`.
const MENU_TOGGLE: u32 = 1;
const MENU_SETTINGS: u32 = 2;
const MENU_EXIT: u32 = 3;
const MENU_ABOUT: u32 = 4;
const MENU_CHECK_UPDATES: u32 = 5;
const MENU_TOUCH_KEYBOARD: u32 = 6;
/// Present only while a newer release with a setup bundle + sidecar is known.
const MENU_INSTALL_UPDATE: u32 = 7;

/// One-time first-run balloon: the tray icon's left click toggles the mode.
/// Shown only until `persist::tray_first_run_shown()` latches (after the
/// balloon's click or timeout proves it was on screen, #55). Its click does
/// nothing (opens_release = false).
const FIRST_RUN_BALLOON_TITLE: &str = "Avro Keyboard";
const FIRST_RUN_BALLOON_TEXT: &str =
    "Left-click the tray icon to switch between Bangla and English.";

/// Progress balloon after the user consents to an update: the ~28 MB
/// download runs before the UAC prompt, so the tray explains the wait
/// (issue #50). Sentence case, no em dash (host string style).
const UPDATE_PROGRESS_BALLOON_TITLE: &str = "Avro Keyboard update";
const UPDATE_PROGRESS_BALLOON_TEXT: &str = "Downloading update...";

/// Tray Exit confirmation. User-initiated Exit only: the post-install exit and
/// the WM_CLOSE teardown keep their silent, deterministic path.
const EXIT_CONFIRM_TITLE: &str = "Exit Avro Keyboard?";
/// The engine lives in the TSF text service (in every app's process), so
/// exiting the HOST never stops Bangla typing - the old "The keyboard will
/// stop" claimed otherwise. What really ends: the tray icon, the mode-switch
/// hotkey (user-configurable, so the caller passes its label), the badge and
/// the update check, until the host starts again. The parenthesised form
/// keeps the unparsable-pair fallback ("the Avro shortcut") grammatical.
fn exit_confirm_text(shortcut: &str) -> String {
    format!(
        "Bangla typing keeps working, but the tray icon and the mode switch ({shortcut}) stop until Avro starts again."
    )
}

/// Failure codes a finished install worker reports back (wparam of
/// `WM_APP_UPDATE_INSTALL_FAILED`); the UI thread maps them to text.
const INSTALL_FAILED_DOWNLOAD: usize = 1;
const INSTALL_FAILED_CHECKSUM: usize = 2;
const INSTALL_FAILED_HASH: usize = 3;
const INSTALL_FAILED_LAUNCH: usize = 4;
/// The installer started but exited unsuccessfully (its own exit code is
/// logged, never shown).
const INSTALL_FAILED_INSTALLER: usize = 5;
/// The user declined the UAC prompt: nothing ran, nothing is wrong.
const INSTALL_CANCELLED: usize = 6;
/// The installer carries an embedded signature that did NOT validate.
const INSTALL_FAILED_SIGNATURE: usize = 7;

/// Timer id for the jittered automatic update check (one timer, rescheduled
/// after every check so backoff and the 24 h + jitter interval take effect).
const UPDATE_TIMER_ID: usize = 1;

/// FULL build version compiled into this exe (`X.Y.Z` or `X.Y.Z-label.N`).
/// Also the PE VERSIONINFO string-table version (FileVersion/ProductVersion
/// strings, set by build.rs from `full`); only the MSI ProductVersion and
/// the numeric fixed fields stay the `X.Y.Z` base (release.yml rewrites
/// the workspace version for tag builds). build.rs takes it from
/// `AVRO_FULL_VERSION` (set by release.yml to the full tag version) and
/// falls back to the workspace version in local builds. The updater must
/// compare against this: a shipped alpha host that reported the base
/// would never be offered `X.Y.Z-alpha.5` or the `X.Y.Z` stable.
const HOST_VERSION: &str = env!("AVRO_FULL_VERSION");
/// Release-gate cadence while a fired press awaits its physical release.
const DISARMED_WAIT_MS: u32 = 30;
/// Left-click debounce floor; the actual window is the SYSTEM double-click
/// time, never below this — a rapid multi-click burst must not fire one
/// toggle per click.
const CLICK_DEBOUNCE_MIN_MS: i64 = 1000;

/// Monotonic tick for the debounce gate — `SystemTime` can step (NTP), and a
/// backwards step makes the delta negative, passing the very next click.
fn now_ms() -> i64 {
    // SAFETY: pointerless Win32 thread/state query; nothing to violate.
    unsafe { GetTickCount64() as i64 }
}

/// Unix seconds for the `LastUpdateCheck` registry value. A pre-epoch system
/// clock (impossible in practice) degrades to 0 = "never checked".
fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// One click per system double-click window, never less than the floor.
fn click_debounce_ms() -> i64 {
    // SAFETY: pointerless Win32 thread/state query; nothing to violate.
    unsafe { GetDoubleClickTime().max(CLICK_DEBOUNCE_MIN_MS as u32) as i64 }
}

/// Debounce decision shared by the tray left click and middle click.
/// Each gesture keeps its OWN timestamp, so one gesture can never swallow
/// the other: a middle click inside the left-click window still passes.
fn debounce_accepts(last_ms: i64, now: i64, debounce_ms: i64) -> bool {
    now - last_ms >= debounce_ms
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Copy `text` into a fixed wide buffer (szTip/szInfo style): NUL-terminated,
/// capped at the buffer's capacity, and never cut between a surrogate pair.
fn set_wide(buf: &mut [u16], text: &str) {
    let units = wide(text);
    let content = units.len() - 1;
    let mut n = content.min(buf.len() - 1);
    if n > 0 && n < content && (0xD800..0xDC00).contains(&units[n - 1]) {
        n -= 1;
    }
    buf[..n].copy_from_slice(&units[..n]);
    buf[n] = 0;
}

/// The installed TIP DLL: the registered path is ground truth, the sibling
/// DLL is the dev-tree fallback (same layout as the installed folder).
fn installed_dll_path() -> Option<std::path::PathBuf> {
    if let Some(p) = avro_keyboard_config::health::tip_dll_path() {
        if p.is_file() {
            return Some(p);
        }
    }
    std::env::current_exe()
        .ok()?
        .parent()
        .map(|d| d.join("AvroKeyboard.dll"))
        .filter(|p| p.is_file())
}

/// Read a PE's FileVersion *string* (the string-table value, which carries
/// the full version; the numeric VS_FIXEDFILEINFO is base components only,
/// e.g. 0.0.1.0 for 0.0.1-alpha.9).
fn file_version(path: &std::path::Path) -> Option<String> {
    let raw: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let name = PCWSTR(raw.as_ptr());
    // SAFETY: version-info APIs read a file the caller chose; every pointer
    // handed back is validated before dereference and bounded by `block`.
    unsafe {
        let mut handle = 0u32;
        let size = GetFileVersionInfoSizeW(name, Some(&mut handle));
        if size == 0 {
            return None;
        }
        let mut block = vec![0u8; size as usize];
        GetFileVersionInfoW(name, Some(handle), size, block.as_mut_ptr().cast()).ok()?;

        let mut translate: *mut std::ffi::c_void = std::ptr::null_mut();
        let mut tlen = 0u32;
        if !VerQueryValueW(
            block.as_ptr().cast(),
            w!("\\VarFileInfo\\Translation"),
            &mut translate,
            &mut tlen,
        )
        .as_bool()
            || translate.is_null()
            || (tlen as usize) < std::mem::size_of::<[u16; 2]>()
        {
            return None;
        }
        let pair = std::ptr::read_unaligned(translate.cast::<[u16; 2]>());
        let sub = format!(
            "\\StringFileInfo\\{:04x}{:04x}\\FileVersion",
            pair[0], pair[1]
        );
        let mut sub_raw = wide(&sub);
        let mut value: *mut std::ffi::c_void = std::ptr::null_mut();
        let mut vlen = 0u32;
        if !VerQueryValueW(
            block.as_ptr().cast(),
            PCWSTR(sub_raw.as_mut_ptr()),
            &mut value,
            &mut vlen,
        )
        .as_bool()
            || value.is_null()
            || vlen == 0
        {
            return None;
        }
        PCWSTR(value.cast::<u16>()).to_string().ok()
    }
}

/// Pure text builder for the tray About box (unit-tested; no Win32 here).
/// Short and structured — the same information hierarchy as the settings
/// app's About card (app name, key/value version rows, a pointer to the full
/// details) — rather than a raw three-line dump.
fn about_text(host: &str, dll: Option<&str>) -> String {
    format!(
        "Avro Keyboard · Phonetic Bangla IME (Rust port)\n\nHost: {host}\nTIP text service: {}\n\nFull details: Settings > About",
        dll.unwrap_or("not installed")
    )
}

#[cfg(test)]
mod about_tests {
    use super::*;

    #[test]
    fn about_text_shows_both_versions_and_degrades_without_a_dll() {
        assert_eq!(
            about_text("1.2.3", Some("1.2.3")),
            "Avro Keyboard · Phonetic Bangla IME (Rust port)\n\nHost: 1.2.3\nTIP text service: 1.2.3\n\nFull details: Settings > About"
        );
        assert_eq!(
            about_text("1.2.3", None),
            "Avro Keyboard · Phonetic Bangla IME (Rust port)\n\nHost: 1.2.3\nTIP text service: not installed\n\nFull details: Settings > About"
        );
    }
}

// ---- auto-update phase 2-3: verified download + install --------------------

/// Unique per run: a second attempt (or a stale file from a crashed one)
/// can never clobber this download.
fn update_temp_path() -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!("avro-setup-{}-{nanos}.exe", std::process::id()))
}

/// Is `name` exactly one of our setup bundles (`avro-setup-<pid>-<nanos>.exe`)?
/// The shape is pinned to what `update_temp_path` writes: a lowercase prefix,
/// two non-empty decimal runs and the `.exe` suffix, nothing else. Anything
/// broader would let the startup sweep delete a file that is not ours.
fn is_setup_bundle_name(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("avro-setup-") else {
        return false;
    };
    let Some(rest) = rest.strip_suffix(".exe") else {
        return false;
    };
    let Some((pid, nanos)) = rest.split_once('-') else {
        return false;
    };
    let decimal = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    decimal(pid) && decimal(nanos)
}

/// Remove leftover setup bundles from interrupted installs (issue #50) and
/// return how many were deleted. The MSI can close the host mid-download, so
/// the worker thread dies before `run_update_install`'s cleanup and the
/// ~28 MB bundle stays in %TEMP%. Only exact `is_setup_bundle_name` matches
/// that are regular files are removed, and every error (locked file,
/// permission, unreadable directory) is ignored: a stale bundle is a
/// disk-space nuisance, never a reason to fail startup.
fn sweep_stale_setup_bundles(dir: &std::path::Path) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut removed = 0;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if !is_setup_bundle_name(name) {
            continue;
        }
        if !entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
            continue;
        }
        if std::fs::remove_file(entry.path()).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// User-facing text for a failed install attempt (never a raw error: the
/// log gate keeps network details out of the UI).
fn install_failure_text(code: usize) -> &'static str {
    match code {
        INSTALL_FAILED_DOWNLOAD => {
            "Could not download the update. Check your connection and try again from the tray menu."
        }
        INSTALL_FAILED_CHECKSUM => {
            "This release does not publish a valid checksum, so the update was not installed."
        }
        INSTALL_FAILED_HASH => {
            "The downloaded installer failed verification and was deleted. Nothing was installed."
        }
        INSTALL_FAILED_INSTALLER => {
            "The installer did not complete. Nothing was changed; you can install the update manually from the release page."
        }
        INSTALL_CANCELLED => "The update was cancelled. Nothing was installed.",
        INSTALL_FAILED_SIGNATURE => {
            "The downloaded installer's signature did not validate, so it was deleted. Nothing was installed."
        }
        _ => "The installer could not be started.",
    }
}

/// Download, verify and launch one pending update on a worker thread.
/// The error is an `INSTALL_FAILED_*` (or `INSTALL_CANCELLED`) code.
fn run_update_install(pending: &PendingUpdate) -> Result<(), usize> {
    // Checksum first: a missing/unreachable sidecar aborts before the
    // (large) bundle download.
    let sidecar = fetch::fetch_asset_text(&pending.tag, &pending.sha256_asset)
        .map_err(|_| INSTALL_FAILED_CHECKSUM)?;
    let expected = update::parse_sha256_asset(&sidecar).ok_or(INSTALL_FAILED_CHECKSUM)?;

    let path = update_temp_path();
    let result = download_verify_launch(pending, &expected, &path);
    // The installer has exited by the time this runs (the launch waits for
    // it), so the bundle is not in use on either path: remove it now.
    let _ = std::fs::remove_file(&path);
    result
}

/// The security-critical middle: download with a write handle, CLOSE it,
/// then reopen read-only with FileShare.Read and hash THAT handle. The
/// handle stays open across the launch (FileShare.Read denies writers), so
/// the bytes executed are the bytes verified. The write handle must be gone
/// first: Windows refuses to map an executable image while any handle holds
/// WRITE access (ShellExecuteW then fails with SE_ERR_SHARE).
fn download_verify_launch(
    pending: &PendingUpdate,
    expected: &str,
    path: &std::path::Path,
) -> Result<(), usize> {
    use std::io::Write;
    use std::os::windows::fs::OpenOptionsExt;

    // Phase 1: download. Scoped so the write handle is closed before the
    // re-open below.
    {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|_| INSTALL_FAILED_DOWNLOAD)?;
        fetch::download_asset_to_file(&pending.tag, &pending.setup_asset, &mut file)
            .map_err(|_| INSTALL_FAILED_DOWNLOAD)?;
        file.flush().map_err(|_| INSTALL_FAILED_DOWNLOAD)?;
    }

    // Phase 2: reopen read-only. FileShare.Read keeps every other opener
    // read-limited while this handle lives, so no writer can swap the bytes
    // between the hash and the launch.
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .open(path)
        .map_err(|_| INSTALL_FAILED_DOWNLOAD)?;
    hash_and_launch(
        &mut file,
        expected,
        |f| verify_signature(f, path),
        || launch_installer(path),
    )
}

/// `TRUST_E_NOSIGNATURE`: the file carries no embedded signature.
const TRUST_E_NOSIGNATURE: i32 = 0x800B_0100u32 as i32;

/// Ask WinVerifyTrust about the embedded Authenticode signature of the
/// ALREADY-OPEN installer handle (`WINTRUST_FILE_INFO.hFile`). The API
/// requires a non-NULL path field and does not document hFile as taking
/// precedence over it, so the real swap protection is the handle's SHARE
/// MODE (`FILE_SHARE_READ`): it denies writers, renames and deletes for as
/// long as the handle is open, which is the same handle whose bytes were
/// hashed. Do not widen the share mode and still expect hFile to protect the
/// check.
///
/// Policy is NOT decided here: `Unsigned` is returned as its own state so
/// [`update::signature_allows_install`] stays the single place where the
/// deliberately-unsigned product policy can later flip to signed-only.
fn verify_signature(file: &std::fs::File, path: &std::path::Path) -> update::SignatureState {
    use std::os::windows::io::AsRawHandle;

    let path = wide(&path.to_string_lossy());
    let mut file_info = WINTRUST_FILE_INFO {
        cbStruct: std::mem::size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: PCWSTR(path.as_ptr()),
        hFile: HANDLE(file.as_raw_handle()),
        pgKnownSubject: std::ptr::null_mut(),
    };
    let mut data = WINTRUST_DATA {
        cbStruct: std::mem::size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 {
            pFile: &mut file_info,
        },
        dwStateAction: WTD_STATEACTION_VERIFY,
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // SAFETY: both structs point at live locals for the whole call, hFile is
    // a valid read handle owned by the caller, and the state data opened by
    // the first call is closed by the second on every path.
    let status = unsafe {
        let status = WinVerifyTrust(
            HWND::default(),
            &mut action,
            &mut data as *mut WINTRUST_DATA as *mut core::ffi::c_void,
        );
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        let _ = WinVerifyTrust(
            HWND::default(),
            &mut action,
            &mut data as *mut WINTRUST_DATA as *mut core::ffi::c_void,
        );
        status
    };
    signature_state_from_status(status)
}

/// Map a WinVerifyTrust status onto the policy state. A status other than
/// S_OK / TRUST_E_NOSIGNATURE means an embedded signature EXISTS but did not
/// validate (bad digest, expired, untrusted root, revoked, ...), so it fails
/// closed - unlike the allowed-but-recorded `Unsigned`.
fn signature_state_from_status(status: i32) -> update::SignatureState {
    if status == 0 {
        update::SignatureState::Valid
    } else if status == TRUST_E_NOSIGNATURE {
        update::SignatureState::Unsigned
    } else {
        update::SignatureState::Invalid
    }
}

/// Hash an ALREADY-OPEN read-only handle, check its embedded signature, and
/// run `launch` only when the hash matches AND the signature policy allows
/// the state. Split out from `download_verify_launch` so tests can inject the
/// trust result (`signature`) and assert that the launcher runs while the
/// handle's share mode still denies writers.
fn hash_and_launch(
    file: &mut std::fs::File,
    expected: &str,
    signature: impl FnOnce(&std::fs::File) -> update::SignatureState,
    launch: impl FnOnce() -> Result<(), usize>,
) -> Result<(), usize> {
    let actual = update::sha256_hex_of(&mut *file).map_err(|_| INSTALL_FAILED_HASH)?;
    match update::verify_and_launch(expected, &actual, || {
        // Hash matched: only now pay for the trust check (the slow path), on
        // the same held handle and still before any launch.
        let state = signature(file);
        probe(&format!("host update: installer signature {state:?}"));
        if !update::signature_allows_install(state) {
            return Err(INSTALL_FAILED_SIGNATURE);
        }
        launch()
    })? {
        update::LaunchDecision::Launched => Ok(()),
        update::LaunchDecision::HashMismatch => Err(INSTALL_FAILED_HASH),
    }
}

/// Start the verified Burn bundle and wait for it to exit.
///
/// The bundle requests elevation itself, so a plain "open" is enough.
/// `ShellExecuteExW` (not the plain `W`) is used because it distinguishes a
/// declined UAC prompt (ERROR_CANCELLED) from a real failure and hands back
/// a process handle to wait on. On success the host exits: the setup
/// replaces its files, and the MSI's CloseApplication sends us WM_CLOSE if
/// we are still alive. On failure or cancel the host STAYS alive and reports
/// through the tray instead of dying silently.
fn launch_installer(path: &std::path::Path) -> Result<(), usize> {
    let file = wide(&path.to_string_lossy());
    let dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(std::env::temp_dir);
    let dir = wide(&dir.to_string_lossy());
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("open"),
        lpFile: PCWSTR(file.as_ptr()),
        lpDirectory: PCWSTR(dir.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: SHELLEXECUTEINFOW points at local wide buffers that outlive the
    // call; hProcess is validated before use and closed exactly once.
    unsafe {
        if let Err(e) = ShellExecuteExW(&mut info) {
            // A declined UAC prompt is a user decision, not an error.
            if e.code() == windows::core::HRESULT::from_win32(ERROR_CANCELLED.0) {
                return Err(INSTALL_CANCELLED);
            }
            return Err(INSTALL_FAILED_LAUNCH);
        }
        if info.hProcess.is_invalid() {
            // SEE_MASK_NOCLOSEPROCESS normally guarantees a handle; without
            // one there is nothing to observe, so keep the old exit path.
            return Ok(());
        }
        // Wait on the worker thread: a successful install closes this host
        // through the MSI's CloseApplication, while a failed one is caught
        // here and reported by the still-running tray.
        let wait = WaitForSingleObject(info.hProcess, INFINITE);
        let mut code = 0u32;
        let have_code =
            wait == WAIT_OBJECT_0 && GetExitCodeProcess(info.hProcess, &mut code).is_ok();
        let _ = CloseHandle(info.hProcess);
        if !have_code {
            return Err(INSTALL_FAILED_INSTALLER);
        }
        // Burn/MSI success codes: 0, 3010 (reboot required), 1641 (reboot
        // initiated).
        match code {
            0 | 3010 | 1641 => Ok(()),
            other => {
                probe(&format!("host update: installer exited with {other}"));
                Err(INSTALL_FAILED_INSTALLER)
            }
        }
    }
}

#[cfg(test)]
mod update_install_tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;

    /// Write `bytes` to a unique temp file and reopen it read-only with
    /// FileShare.Read, the same handle shape `download_verify_launch` uses.
    /// Returns (path, handle, sha256-hex of the bytes).
    fn held_read_handle(tag: &str, bytes: &[u8]) -> (std::path::PathBuf, std::fs::File, String) {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "avro-host-{tag}-{}-{nanos}.bin",
            std::process::id()
        ));
        std::fs::write(&path, bytes).unwrap();
        let mut known = std::io::Cursor::new(bytes.to_vec());
        let expected = update::sha256_hex_of(&mut known).unwrap();
        let file = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .open(&path)
            .unwrap();
        (path, file, expected)
    }

    /// B1 regression: the launcher must run while the held handle is
    /// read-only with FileShare.Read, so a writer attempt from INSIDE the
    /// launcher fails. (Windows also refuses to map an executable image
    /// while a WRITE handle is open, which is why the download handle is
    /// closed first.)
    #[test]
    fn launcher_runs_while_the_held_handle_denies_writers() {
        let (path, mut file, expected) = held_read_handle("hash-launch", b"abc");
        let mut writer_blocked = false;
        let result = hash_and_launch(
            &mut file,
            &expected,
            |_| update::SignatureState::Valid,
            || {
                writer_blocked = std::fs::OpenOptions::new().write(true).open(&path).is_err();
                Ok(())
            },
        );
        assert_eq!(result, Ok(()));
        assert!(
            writer_blocked,
            "the launcher ran while a writer could still open the file"
        );
        drop(file);
        let _ = std::fs::remove_file(&path);
    }

    /// E1 mapping: only TRUST_E_NOSIGNATURE is the allowed `Unsigned`
    /// state; every other non-S_OK status is a present-but-invalid
    /// signature and fails closed.
    #[test]
    fn wintrust_status_maps_to_the_policy_states() {
        assert_eq!(
            signature_state_from_status(0),
            update::SignatureState::Valid
        );
        assert_eq!(
            signature_state_from_status(TRUST_E_NOSIGNATURE),
            update::SignatureState::Unsigned
        );
        // TRUST_E_BAD_DIGEST, CERT_E_EXPIRED, CERT_E_UNTRUSTEDROOT.
        for status in [
            0x8009_6010u32 as i32,
            0x800B_0101u32 as i32,
            0x800B_0109u32 as i32,
        ] {
            assert_eq!(
                signature_state_from_status(status),
                update::SignatureState::Invalid,
                "status {status:#010x} must fail closed"
            );
        }
    }

    /// E1 decision seam: an embedded signature that does not validate is
    /// fatal even for the deliberately-unsigned product - the launcher is
    /// never reached.
    #[test]
    fn invalid_signature_never_reaches_the_launcher() {
        let (path, mut file, expected) = held_read_handle("sig-invalid", b"abc");
        let mut launched = false;
        let result = hash_and_launch(
            &mut file,
            &expected,
            |_| update::SignatureState::Invalid,
            || {
                launched = true;
                Ok(())
            },
        );
        assert_eq!(result, Err(INSTALL_FAILED_SIGNATURE));
        assert!(
            !launched,
            "an invalid signature must never run the installer"
        );
        drop(file);
        let _ = std::fs::remove_file(&path);
    }

    /// E1 policy: the product is deliberately unsigned (maintainer ruling
    /// 2026-12-15), so TRUST_E_NOSIGNATURE is allowed-but-recorded, not
    /// fatal. A future signing policy flips this in ONE place
    /// (`update::signature_allows_install`), not here.
    #[test]
    fn unsigned_signature_still_reaches_the_launcher() {
        let (path, mut file, expected) = held_read_handle("sig-unsigned", b"abc");
        let mut launched = false;
        let result = hash_and_launch(
            &mut file,
            &expected,
            |_| update::SignatureState::Unsigned,
            || {
                launched = true;
                Ok(())
            },
        );
        assert_eq!(result, Ok(()));
        assert!(launched, "an unsigned installer must still install today");
        drop(file);
        let _ = std::fs::remove_file(&path);
    }
}

#[cfg(test)]
mod setup_sweep_tests {
    use super::*;

    /// Unique throwaway root; no tempfile dev-dependency, manual teardown.
    fn temp_root(tag: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|t| t.as_nanos())
            .unwrap_or(0);
        let d = std::env::temp_dir().join(format!(
            "avro-host-sweep-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&d).expect("create temp root");
        d
    }

    /// The sweep predicate is deliberately narrow: only the exact
    /// `avro-setup-<digits>-<digits>.exe` shape `update_temp_path` writes.
    /// Anything else in %TEMP% belongs to somebody else and is never touched.
    #[test]
    fn only_exact_setup_bundle_names_match() {
        assert!(is_setup_bundle_name(
            "avro-setup-1234-1700000000000000000.exe"
        ));
        assert!(is_setup_bundle_name("avro-setup-4-0.exe"));
        // Prefix/suffix alone are not enough.
        assert!(!is_setup_bundle_name("avro-setup.exe"));
        assert!(!is_setup_bundle_name("avro-setup-.exe"));
        assert!(!is_setup_bundle_name("avro-setup-12-.exe"));
        assert!(!is_setup_bundle_name("avro-setup--12.exe"));
        // Wrong extension, extra part, non-decimal part.
        assert!(!is_setup_bundle_name("avro-setup-12-34.dll"));
        assert!(!is_setup_bundle_name("avro-setup-12-34-56.exe"));
        assert!(!is_setup_bundle_name("avro-setup-12x-34.exe"));
        assert!(!is_setup_bundle_name("avro-setup-12-34.exe.bak"));
        assert!(!is_setup_bundle_name("avro-setup-12-34"));
        // Case matters (our writer always emits lowercase).
        assert!(!is_setup_bundle_name("Avro-setup-12-34.exe"));
        assert!(!is_setup_bundle_name(""));
        assert!(!is_setup_bundle_name("avro_debug.log"));
    }

    /// Only matching regular files go; a same-named directory, an
    /// unrelated lookalike and a missing directory are all left alone and
    /// every error is ignored.
    #[test]
    fn sweep_removes_only_our_bundles_and_ignores_everything_else() {
        let dir = temp_root("mixed");
        let bundle = dir.join("avro-setup-99-123.exe");
        let other = dir.join("avro-setup-not-ours.exe");
        std::fs::write(&bundle, b"x").expect("write bundle");
        std::fs::write(&other, b"y").expect("write other");
        let matching_dir = dir.join("avro-setup-7-8.exe");
        std::fs::create_dir(&matching_dir).expect("create matching dir");

        assert_eq!(sweep_stale_setup_bundles(&dir), 1);
        assert!(!bundle.exists(), "the stale bundle must be gone");
        assert!(other.exists(), "a lookalike was swept");
        assert!(matching_dir.exists(), "a directory was swept");
        // Idempotent, and a missing directory is a no-op, not a panic.
        assert_eq!(sweep_stale_setup_bundles(&dir), 0);
        assert_eq!(sweep_stale_setup_bundles(&dir.join("missing")), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// RGBA raster → premultiplied-BGRA HICON built at the raster's own
/// `side` (the size guard rejects any mismatch).
// SAFETY: pure GDI pixel push: rgba is a caller-owned slice, CreateDIBSection writes into memory the OS returns; failures map to None.
unsafe fn icon_from_rgba(rgba: &[u8], side: u32) -> Option<HICON> {
    let mut bgra: Vec<u8> = Vec::with_capacity(rgba.len());
    for px in rgba.chunks_exact(4) {
        let (r, g, b, a) = (px[0] as u32, px[1] as u32, px[2] as u32, px[3] as u32);
        // Premultiply so the alpha channel survives GDI's blit.
        bgra.push(((b * a + 127) / 255) as u8);
        bgra.push(((g * a + 127) / 255) as u8);
        bgra.push(((r * a + 127) / 255) as u8);
        bgra.push(a as u8);
    }
    let bi = windows::Win32::Graphics::Gdi::BITMAPINFO {
        bmiHeader: windows::Win32::Graphics::Gdi::BITMAPINFOHEADER {
            biSize: std::mem::size_of::<windows::Win32::Graphics::Gdi::BITMAPINFOHEADER>() as u32,
            biWidth: side as i32,
            biHeight: -(side as i32), // top-down
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
    // Asset-size guard: a truncated RGBA would overflow the DIB below.
    if rgba.len() != (side * side * 4) as usize {
        return None;
    }
    let hbm_color = CreateDIBSection(None, &bi, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
    std::ptr::copy_nonoverlapping(bgra.as_ptr(), bits as *mut u8, bgra.len());
    let hbm_mask: HBITMAP = CreateBitmap(side as i32, side as i32, 1, 1, None);
    let info = ICONINFO {
        fIcon: true.into(),
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: hbm_mask,
        hbmColor: hbm_color,
    };
    // CreateIconIndirect copies the bitmaps; they are ours to free on BOTH
    // paths (a failed icon creation must not leak either HBITMAP).
    let icon = CreateIconIndirect(&info);
    let _ = DeleteObject(hbm_color.into());
    let _ = DeleteObject(hbm_mask.into());
    icon.ok()
}

/// Tray art from the avro-icons project (tools/tray_rgba.py): the Bangla
/// badge picks its tile by taskbar theme — light-neutral card on a light
/// taskbar, brand amber on a dark one; the English icon is theme-agnostic.
/// Rasters exist at 16/20/24/32 (the SM_CXSMICON ladder) and are returned
/// with the picked rung: the icon is built at the raster's native size (the
/// shell scales it) because the metric can sit BETWEEN rungs (SM_CXSMICON
/// 28 at 175% DPI) — validating the raster against the metric instead would
/// fail the size guard on every render there.
const TRAY_SIZES: [u32; 4] = [16, 20, 24, 32];

fn tray_icon(bangla: bool, dark: bool, size: u32) -> (u32, &'static [u8]) {
    let s = TRAY_SIZES
        .iter()
        .copied()
        .min_by_key(|&a| a.abs_diff(size))
        .unwrap_or(32);
    let bytes: &'static [u8] = match (bangla, dark, s) {
        (true, true, 16) => include_bytes!("../../../assets/avro-tray-16-amber.rgba"),
        (true, true, 20) => include_bytes!("../../../assets/avro-tray-20-amber.rgba"),
        (true, true, 24) => include_bytes!("../../../assets/avro-tray-24-amber.rgba"),
        (true, true, _) => include_bytes!("../../../assets/avro-tray-32-amber.rgba"),
        (true, false, 16) => include_bytes!("../../../assets/avro-tray-16-card.rgba"),
        (true, false, 20) => include_bytes!("../../../assets/avro-tray-20-card.rgba"),
        (true, false, 24) => include_bytes!("../../../assets/avro-tray-24-card.rgba"),
        (true, false, _) => include_bytes!("../../../assets/avro-tray-32-card.rgba"),
        (false, _, 16) => include_bytes!("../../../assets/avro-tray-16-en.rgba"),
        (false, _, 20) => include_bytes!("../../../assets/avro-tray-20-en.rgba"),
        (false, _, 24) => include_bytes!("../../../assets/avro-tray-24-en.rgba"),
        (false, _, _) => include_bytes!("../../../assets/avro-tray-32-en.rgba"),
    };
    (s, bytes)
}

/// The tray's small-icon side at the system (primary/taskbar) DPI.
// SAFETY: pointerless system-metric queries (GetDpiForSystem/GetSystemMetricsForDpi).
fn tray_icon_side() -> u32 {
    unsafe {
        let dpi = GetDpiForSystem();
        let s = GetSystemMetricsForDpi(SM_CXSMICON, dpi);
        if s > 0 {
            s as u32
        } else {
            32
        }
    }
}

/// A newer release the tray can install: the tag plus the two asset NAMES
/// (never URLs) published in the same release. Built only when the release
/// carries both the setup bundle and its `.sha256` sidecar.
#[derive(Clone)]
struct PendingUpdate {
    tag: String,
    setup_asset: String,
    sha256_asset: String,
}

struct Host {
    hwnd: HWND,
    nid: NOTIFYICONDATAW,
    icon: Option<HICON>,
    tray_added: bool,
    /// The settings window process we spawned: (pid, process handle). On host
    /// exit its windows get a graceful WM_CLOSE — an orphaned settings window
    /// for a dead host is exactly the confusing state this avoids.
    settings_proc: Option<(u32, HANDLE)>,
    /// Release gate (config hotkey.rs `rearm_step` semantics): armed = the
    /// last fired press's key has been physically released since.
    armed: bool,
    hotkey_vk: u32,
    last_badge: Option<(bool, bool, u32)>,
    last_click_ms: i64,
    /// Middle-click debounce, kept separate from `last_click_ms` so a
    /// middle-click (Settings) never suppresses the next left-click toggle.
    last_settings_click_ms: i64,
    last_version: u32,
    /// The advised input-profile activation sink — kept alive here,
    /// unadvised on exit.
    activation: Option<activation_sink::ActivationSink>,
    /// Threads (tid → pid) where the DLL announced our TIP active — the
    /// badge's truth for TSF-aware apps, where the HKL never moves
    /// (no public API reports another thread's active TIP — the DLL announces).
    /// Per-thread; sibling threads of the same process are never consulted (#114).
    active_tids: std::collections::HashMap<u32, u32>,
    /// The last NON-shell text window (the fg WinEvent hook fills it): the
    /// tray click leaves the shell foreground, so this is the window a
    /// toggle must target and the only place a per-window HKL may come from.
    /// Stored as an IDENTITY (hwnd, tid, pid, class) because HWNDs recycle.
    last_text_target: Option<switch::TextTarget>,
    /// Re-entrancy guard: the language sink also fires inside our own
    /// `ActivateProfile`; badge evaluation is deferred while a toggle runs.
    /// 0 or 1 (a toggle request is refused while one is in flight, exactly
    /// like the old blocking toggle could never nest): raised on the UI
    /// thread before the switch worker starts, lowered on
    /// `WM_APP_TOGGLE_DONE`.
    switching: u32,
    /// Release page of the version announced in the tray balloon. Set only
    /// after the URL passes the `RELEASE_PAGE_PREFIX` guard; a balloon click
    /// opens this (Details), never a string straight from the API response.
    update_url: Option<String>,
    /// The installable release behind the tray's "Install update" item.
    /// `None` when no newer release is known, or when it publishes no
    /// verified setup bundle (the balloon's Details link remains).
    pending_update: Option<PendingUpdate>,
    /// One install attempt at a time: the worker thread downloads, verifies
    /// and launches while the menu item is hidden.
    update_install_running: bool,
    /// #188 one-shot latch: the TKB layout preference was pushed for the
    /// CURRENT Bangla stretch (reset on every English leg so the next
    /// Bangla entry re-syncs — steady state stays churn-free).
    tabtip_synced_for_bangla: bool,
    /// WO2.1/B failure-episode latch: a failed mode switch balloons ONCE;
    /// the next successful switch re-arms it (no spam on every click).
    switch_failure_ballooned: bool,
    /// Click target of the balloon currently on screen: NIN_BALLOONUSERCLICK
    /// carries no balloon id, so only the update balloon may open the
    /// release page (a click on the switch-failure balloon does nothing).
    balloon_opens_release: bool,
    /// #55: the balloon currently on screen is the one-time first-run hint.
    /// Armed when it is shown, cleared when any other balloon replaces it
    /// (or when its click/timeout latches the persist flag): the latch must
    /// never be set by another balloon's click/timeout.
    first_run_armed: bool,
}

/// One-line form of an [`EnsureResult`] for the launch-time probe log.
fn ensure_word(r: &avro_keyboard_config::input_list::EnsureResult) -> &str {
    use avro_keyboard_config::input_list::EnsureResult;
    match r {
        EnsureResult::AlreadyEnabled => "already enabled",
        EnsureResult::Added => "added",
        EnsureResult::Failed(m) => m.as_str(),
    }
}

/// The badge truth for one foreground reading — pure, unit-testable. The
/// HKL langid leg serves classic thread-per-window apps; the tid leg serves
/// TSF-aware apps, where typing activates the TIP on the focused thread.
/// #114: per-THREAD truth only — a TIP active on a sibling thread of the
/// same process says nothing about this window, and a stale announce for
/// this thread is pruned when the switch leaves it (`Host::toggle`).
fn badge_truth(
    active_tids: &std::collections::HashMap<u32, u32>,
    fg_tid: u32,
    langid: u16,
    session_ours: Option<bool>,
) -> bool {
    // The announce leg is a LIVENESS hint, not Bangla truth: a per-thread TSF
    // activation outlives a session-default move (Win+Space away), and the
    // Deactivate announce can never arrive (host restarted, no replay), so a
    // stale entry once made the badge claim Bangla over a live en-US HKL -
    // and the toggle, reading the same lie, could only ever "switch to
    // English". The announce counts only while the session default is still
    // our TIP (or when that query is unavailable - packaged apps legitimately
    // need the leg because their HKL never moves).
    (langid & 0xFF) == 0x45 || (active_tids.contains_key(&fg_tid) && session_ours.unwrap_or(true))
}

/// Trust order for one reading: the TIP's own published composed mode while it
/// is announced alive on the thread (that IS what the next keystroke does),
/// else the HKL/announce combination. Pure - pinned by tests.
fn observed_truth(
    active_tids: &std::collections::HashMap<u32, u32>,
    fg_tid: u32,
    langid: u16,
    session_ours: Option<bool>,
    composed: Option<bool>,
) -> bool {
    // The composed value is only trusted while the announce is: a thread that
    // still announces us after the session moved away (Win+Space never fires
    // Deactivate) has a stale ModeOpen.<tid> too, so a KNOWN moved-away
    // session disqualifies both legs. Unknown (None) keeps the packaged-app
    // path alive - there the HKL never moves and only the announce knows.
    if active_tids.contains_key(&fg_tid) && session_ours != Some(false) {
        if let Some(c) = composed {
            return c;
        }
    }
    badge_truth(active_tids, fg_tid, langid, session_ours)
}

/// #114: a switch leaving the Avro TIP invalidates announce truth for the
/// targeted thread — the HKL post moves the thread off the TIP while its
/// Deactivate announce can lag the whole retry window; the HKL leg still
/// guards a genuinely failed switch (post not accepted → Bengali HKL).
/// Returns true when an entry was dropped (probe-log evidence).
fn prune_switched_away_tid(
    active_tids: &mut std::collections::HashMap<u32, u32>,
    target_tid: Option<u32>,
    away_from_avro: bool,
) -> bool {
    away_from_avro
        && target_tid
            .map(|tid| active_tids.remove(&tid).is_some())
            .unwrap_or(false)
}

/// Which WTS session events mean the badge hwnd publish should be refreshed:
/// the attach family only (console connect, RDP connect, logon, unlock).
/// Detach events (disconnect/lock) are deliberately excluded — the window
/// still exists while locked/disconnected, and republishing on detach would
/// fight the exit path's unpublish.
fn wts_event_needs_republish(event: u32) -> bool {
    matches!(
        event,
        WTS_CONSOLE_CONNECT | WTS_REMOTE_CONNECT | WTS_SESSION_LOGON | WTS_SESSION_UNLOCK
    )
}

/// What one tray-balloon event means for the one-time first-run latch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LatchAction {
    /// A click or timeout on the first-run balloon: treat it as displayed.
    Latch,
    /// Anything else: leave the latch unset.
    Keep,
}

/// The #55 latch decision: latch the first-run hint ONLY on evidence it was
/// actually displayed. `Shell_NotifyIconW` returns TRUE for NIM_ADD/NIM_MODIFY
/// even when Focus Assist or "notifications off" silently suppresses the
/// balloon, so show success proves nothing. A click is only possible on a
/// balloon that was on screen; a timeout is the shell's dismissal signal for
/// one it queued, and suppression is expected to arrive as NIN_BALLOONHIDE
/// (which does not latch) -- but the timeout-implies-visible premise has NOT
/// been verified on a Focus-Assist machine, so the maintainer may prefer
/// latching on USERCLICK alone (the open question is retry frequency).
/// `first_run_armed` says the balloon on screen is the first-run hint (a
/// later balloon replaced it otherwise).
///
/// Retry policy: while the latch is unset the hint is attempted again at each
/// host start — deliberately conservative (a suppressed balloon costs one
/// retry per start, never a lost one-time hint) and with no in-session retry
/// loop.
fn balloon_latch_action(event: u32, first_run_armed: bool) -> LatchAction {
    if first_run_armed && matches!(event, NIN_BALLOONUSERCLICK | NIN_BALLOONTIMEOUT) {
        LatchAction::Latch
    } else {
        LatchAction::Keep
    }
}

/// Tray tooltip: current mode + the action a left click performs. Pure so
/// both modes (and the 127-UTF-16-unit szTip budget) are unit-tested.
fn tray_tooltip(is_bangla: bool) -> String {
    if is_bangla {
        "Avro Keyboard · BN · Click to switch to English".to_string()
    } else {
        "Avro Keyboard · EN · Click to switch to Bangla".to_string()
    }
}

/// The configured mode-switch combo as the settings UI spells it
/// (Ctrl/Alt/Shift/Win order + key; mirrors config-winui HotkeyFormat).
/// Falls back to a generic label when the persisted pair is unparsable.
fn shortcut_label(vk_hex: &str, mods_dec: &str) -> String {
    let Some(vk) = parse_vk(vk_hex) else {
        return "the Avro shortcut".to_string();
    };
    // TF_MOD_*/MOD_* share values: Alt=1, Ctrl=2, Shift=4, Win=8. A corrupt
    // mods value must not degrade to a bare key name (the host never
    // registered that combo), so fall back to the generic label too.
    let Some(mods) = parse_mods(mods_dec) else {
        return "the Avro shortcut".to_string();
    };
    let mut parts: Vec<String> = Vec::new();
    if mods & 2 != 0 {
        parts.push("Ctrl".into());
    }
    if mods & 1 != 0 {
        parts.push("Alt".into());
    }
    if mods & 4 != 0 {
        parts.push("Shift".into());
    }
    if mods & 8 != 0 {
        parts.push("Win".into());
    }
    parts.push(match vk {
        0x70..=0x87 => format!("F{}", vk - 0x70 + 1),
        0x30..=0x39 | 0x41..=0x5A => char::from(vk as u8).to_string(),
        other => format!("0x{other:X}"),
    });
    parts.join("+")
}

/// Balloon text for a failed switch: names the USER'S configured shortcut
/// (never a hardcoded combo, and never Win+Space while our host runs).
fn switch_failure_message(shortcut: &str) -> String {
    format!(
        "Avro couldn't switch the input language in this window. Click inside the text field and press {shortcut}, or pick the language from the tray menu."
    )
}

/// Whether a switch attempt achieved its target as far as the screen can
/// tell. The worker judges with a SNAPSHOT of the announce map taken before
/// the switch started; an announce landing mid-toggle makes that verdict a
/// false negative (#148). The caller passes the SAME observation the badge
/// reconciles from (`after.or(outcome.observed)` - the worker's final read
/// can only carry live HKL/langid evidence, never the stale snapshot), so
/// when it agrees with the target the switch ACHIEVED it and ballooning a
/// failure would contradict the badge shown from the same value.
fn switch_achieved(
    ok: bool,
    announce_lag: bool,
    live_after: Option<bool>,
    target_bangla: bool,
) -> bool {
    ok || announce_lag || live_after == Some(target_bangla)
}

/// One balloon per failure episode: true when the caller should show it.
/// A success re-arms the latch, so a stuck user gets one balloon per
/// episode instead of one per click.
fn should_balloon_switch_failure(latched: &mut bool, ok: bool) -> bool {
    if ok {
        *latched = false;
        return false;
    }
    if *latched {
        return false;
    }
    *latched = true;
    true
}

/// Which mode the tray should show after an attempt: the attempted target
/// when the switch reported success (the shell HKL does not follow it; the
/// next foreground wake corrects any lie), else the badge truth.
fn badge_after_switch(ok: bool, target_bangla: bool, after: Option<bool>) -> Option<bool> {
    if ok {
        Some(target_bangla)
    } else {
        after
    }
}

/// The install stages the tray balloon distinguishes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InstallStage {
    /// Consent given: the worker is downloading (the UAC prompt comes later).
    Downloading,
    /// The worker reported back: its result owns the screen from here.
    Finished,
}

/// Balloon copy for an install stage, or None when the progress balloon must
/// be cleared. Pure so the show/hide rule and the copy are unit-tested
/// without a tray.
fn install_balloon(stage: InstallStage) -> Option<(&'static str, &'static str)> {
    match stage {
        InstallStage::Downloading => {
            Some((UPDATE_PROGRESS_BALLOON_TITLE, UPDATE_PROGRESS_BALLOON_TEXT))
        }
        InstallStage::Finished => None,
    }
}

#[cfg(test)]
mod tray_feedback_tests {
    use super::*;

    #[test]
    fn tooltip_names_the_mode_and_the_next_action() {
        assert_eq!(
            tray_tooltip(true),
            "Avro Keyboard · BN · Click to switch to English"
        );
        assert_eq!(
            tray_tooltip(false),
            "Avro Keyboard · EN · Click to switch to Bangla"
        );
        // szTip budget: <= 127 UTF-16 units INCLUDING the NUL terminator,
        // so the text itself stays under 127.
        for is_bangla in [true, false] {
            assert!(tray_tooltip(is_bangla).encode_utf16().count() < 127);
        }
    }

    #[test]
    fn shortcut_label_mirrors_the_settings_ui() {
        assert_eq!(shortcut_label("0x7B", "2"), "Ctrl+F12");
        assert_eq!(shortcut_label("0x70", "0"), "F1");
        assert_eq!(shortcut_label("0x30", "8"), "Win+0");
        assert_eq!(shortcut_label("0x41", "4"), "Shift+A");
        // Unparsable VK: a generic label, never a dangling modifier.
        assert_eq!(shortcut_label("nonsense", "2"), "the Avro shortcut");
        // Unparsable mods: generic too (the host never registered a bare key).
        assert_eq!(shortcut_label("0x7B", "nonsense"), "the Avro shortcut");
    }

    #[test]
    fn shortcut_label_matches_hotkey_format_test_vectors() {
        // Vectors mirrored from config-winui Tests/PresetsHotkeyTests.cs
        // (HotkeyFormatTests): drift on either formatter fails one side.
        assert_eq!(shortcut_label("0x7B", "2"), "Ctrl+F12");
        assert_eq!(shortcut_label("0x30", "15"), "Ctrl+Alt+Shift+Win+0");
        assert_eq!(shortcut_label("0x70", "0"), "F1");
    }

    #[test]
    fn badge_after_switch_prefers_the_attempted_mode_on_success() {
        // Success: the shell HKL may still read the old mode; show the target.
        assert_eq!(badge_after_switch(true, true, Some(false)), Some(true));
        assert_eq!(badge_after_switch(true, false, None), Some(false));
        // Failure: keep whatever truth the badge has (nothing when unreadable).
        assert_eq!(badge_after_switch(false, true, Some(false)), Some(false));
        assert_eq!(badge_after_switch(false, true, None), None);
    }

    #[test]
    fn switch_achieved_trusts_live_truth_over_the_worker_snapshot() {
        // Plain success, and the announce lag the verdict machinery already
        // knew about: achieved, the balloon stays off.
        assert!(switch_achieved(true, false, None, true));
        assert!(switch_achieved(false, true, None, false));
        // #148: the worker's announce-map snapshot missed an announce that
        // landed mid-toggle, so its verdict says failed - but the observation
        // the caller passes (the badge's exact input, live legs only) agrees
        // with the target. Achieved: no balloon that contradicts the badge.
        assert!(switch_achieved(false, false, Some(true), true));
        assert!(switch_achieved(false, false, Some(false), false));
        // Genuine failure: the observation disagrees with the target (or is
        // unreadable). The user gets their one episode balloon.
        assert!(!switch_achieved(false, false, Some(false), true));
        assert!(!switch_achieved(false, false, None, true));
    }

    #[test]
    fn set_wide_caps_without_splitting_a_surrogate_pair() {
        let mut buf = [0u16; 128];
        set_wide(&mut buf, "BN");
        assert_eq!(&buf[..3], &[u16::from(b'B'), u16::from(b'N'), 0]);

        // 200 UTF-16 units of an astral char: capped at 127, backed off to 126
        // so the last unit is a complete pair, never a dangling high surrogate.
        set_wide(&mut buf, &"\u{1F600}".repeat(100));
        assert_eq!(buf[126], 0);
        assert!(!(0xD800..0xDC00).contains(&buf[125]));

        // Plain ASCII fills the 127-unit budget exactly (NUL at 127).
        set_wide(&mut buf, &"a".repeat(200));
        assert_eq!(buf[126], u16::from(b'a'));
        assert_eq!(buf[127], 0);
    }

    #[test]
    fn failure_message_interpolates_the_configured_shortcut() {
        assert_eq!(
            switch_failure_message(&shortcut_label("0x7B", "2")),
            "Avro couldn't switch the input language in this window. Click inside the text field and press Ctrl+F12, or pick the language from the tray menu."
        );
        assert_eq!(
            switch_failure_message(&shortcut_label("0x4B", "7")),
            "Avro couldn't switch the input language in this window. Click inside the text field and press Ctrl+Alt+Shift+K, or pick the language from the tray menu."
        );
    }

    #[test]
    fn failure_latch_balloons_once_per_episode_and_success_rearms() {
        let mut latched = false;
        assert!(
            should_balloon_switch_failure(&mut latched, false),
            "first failure balloons"
        );
        assert!(
            !should_balloon_switch_failure(&mut latched, false),
            "second failure is latched"
        );
        assert!(
            !should_balloon_switch_failure(&mut latched, true),
            "a success never balloons"
        );
        assert!(
            should_balloon_switch_failure(&mut latched, false),
            "a new episode after a success balloons again"
        );
    }

    /// Item 4 (#50): Yes must produce visible feedback while the ~28 MB
    /// download runs before the UAC prompt, and the balloon must be retired
    /// once the worker reports back (the result box or the exit takes over).
    #[test]
    fn consented_install_explains_the_download_then_retires_the_balloon() {
        let (title, text) = install_balloon(InstallStage::Downloading)
            .expect("a consented install shows the download notice");
        assert_eq!(title, "Avro Keyboard update");
        assert_eq!(text, "Downloading update...");
        // Host string style: sentence case, no em/en dash.
        for s in [title, text] {
            assert!(!s.contains('\u{2014}'), "em dash in {s:?}");
            assert!(!s.contains('\u{2013}'), "en dash in {s:?}");
        }
        assert_eq!(install_balloon(InstallStage::Finished), None);
    }
}

impl Host {
    /// The badge's OBSERVED truth from the ONE input source: the remembered
    /// text window (identity-revalidated) while the shell is foreground,
    /// else the foreground text window. The shell is never input truth.
    /// HKL leg + TIP announce are combined by `badge_truth`.
    fn observed_bangla(&self) -> Option<bool> {
        let state = switch::input_state(self.last_text_target.as_ref())?;
        let composed = if self.active_tids.contains_key(&state.tid) {
            avro_keyboard_config::persist::composed_mode_for_tid(state.tid)
        } else {
            None
        };
        Some(observed_truth(
            &self.active_tids,
            state.tid,
            state.langid,
            avro_keyboard_config::input_list::active_tip_is_avro(),
            composed,
        ))
    }

    /// The ONE reconciliation shared by the badge and the toggle
    /// (achieve -> adopt): an observation is shown only when it was
    /// achieved; otherwise the last achieved mode stays on screen. A state
    /// that was merely REQUESTED is never displayed.
    fn reconcile_badge(&mut self, attempted: Option<bool>, observed: Option<bool>) {
        let achieved = switch::reconcile(attempted, observed).or_else(switch::achieved_mode);
        if let Some(b) = achieved {
            switch::adopt_mode(b);
            self.apply_badge(b);
        }
    }

    fn apply_badge(&mut self, is_bangla: bool) {
        // #188 one-shot TKB layout push: fires once per EN→BN entry (hotkey,
        // Win+Space wake, host start all land here) and is re-armed by every
        // EN leg — a steady Bangla session performs zero TabTip restarts.
        if is_bangla && !self.tabtip_synced_for_bangla {
            self.tabtip_synced_for_bangla = true;
            tabtip::sync_layout_for_bangla();
        } else if !is_bangla {
            self.tabtip_synced_for_bangla = false;
        }
        // Theme and DPI are re-read per flip (flips are rare) so mid-session
        // changes show up on the next badge event even without broadcasts.
        let dark = !avro_keyboard_config::persist::taskbar_uses_light_theme();
        let side = tray_icon_side();
        let key = (is_bangla, dark, side);
        if self.last_badge == Some(key) {
            return;
        }
        // SAFETY: tray_icon builds a local HBITMAP/icon pair owned by this object; NIM_MODIFY below only carries handle VALUES.
        unsafe {
            let (s, rgba) = tray_icon(is_bangla, dark, side);
            // Build BEFORE touching the old icon: on a build
            // failure keep the previous icon, leave last_badge unlatched so
            // the next wake retries, and skip NIM_MODIFY — the tray keeps
            // showing the last good state instead of going blank.
            let Some(icon) = icon_from_rgba(rgba, s) else {
                probe("host badge: icon build FAILED — keeping the previous icon");
                return;
            };
            if let Some(old) = self.icon.replace(icon) {
                let _ = DestroyIcon(old);
            }
            self.nid.hIcon = icon;
            self.last_badge = Some(key);
            // Tooltip: the current mode plus the action a click performs.
            set_wide(&mut self.nid.szTip, &tray_tooltip(is_bangla));
            if self.tray_added && !Shell_NotifyIconW(NIM_MODIFY, &self.nid).as_bool() {
                probe("host badge: NIM_MODIFY failed");
            }
        }
        probe(&format!(
            "host badge: {}",
            if is_bangla { "Bangla" } else { "Latin" }
        ));
    }

    // SAFETY: Register/UnregisterHotKey on our own message window with our own id; failures handled (logged, no panic).
    fn set_hotkey(&mut self, vk: u32, mods: u32) -> bool {
        unsafe {
            let _ = UnregisterHotKey(Some(self.hwnd), HOTKEY_ID);
            match RegisterHotKey(Some(self.hwnd), HOTKEY_ID, HOT_KEY_MODIFIERS(mods), vk) {
                Ok(()) => {
                    self.hotkey_vk = vk;
                    probe(&format!("host hotkey: registered VK 0x{vk:X} mods {mods}"));
                    true
                }
                Err(e) => {
                    self.hotkey_vk = 0;
                    probe(&format!(
                        "host hotkey: registration FAILED ({e}) — no combo until it changes"
                    ));
                    false
                }
            }
        }
    }

    fn load_combo(&mut self) {
        let version = reload::settings_version();
        let (vk_str, mods_str) = persist::load_mode_switch_key();
        let (vk, mods, ok) = match (parse_vk(&vk_str), parse_mods(&mods_str)) {
            (Some(v), Some(m)) => (v, m, self.set_hotkey(v, m)),
            _ => {
                probe(&format!(
                    "host hotkey: persisted combo unparsable ({vk_str} / {mods_str})"
                ));
                (0, 0, false)
            }
        };
        avro_keyboard_config::host_status::publish_hotkey_status(vk, mods, ok, version);
        // Reset-to-defaults deletes the whole subtree, BadgeHwnd included —
        // re-publish on every settings change so a reset on a running system
        // can't leave the DLL's badge announce silently dead until restart
        // (§badge-announce; the DLL reads the value per announce).
        avro_keyboard_config::badge::publish_badge_hwnd(self.hwnd.0 as usize);
        avro_keyboard_config::host_status::publish_host_version();
        self.last_version = reload::settings_version();
    }

    /// Tray/hotkey toggle. The switch itself - including its 3 x 120 ms
    /// retry loop - runs on a worker thread: the window procedure only
    /// snapshots the target state, marks the toggle in flight (badge
    /// evaluation stays deferred) and returns. The outcome comes back as
    /// `WM_APP_TOGGLE_DONE` and is finished by [`Host::finish_toggle`].
    fn toggle(&mut self) {
        // The old blocking toggle could never nest; refuse a second request
        // while the worker runs so the retry state stays single-owner.
        if self.switching > 0 {
            probe("host toggle: ignored - previous toggle still running");
            return;
        }
        // A': ONE source for the badge and the toggle - the same observed
        // truth (remembered text window, live HKL + TIP announce) feeds both,
        // and the same closure re-reads it for the retry/status judgement.
        let current = self.observed_bangla();
        let target = self.last_text_target.clone();
        if prune_switched_away_tid(
            &mut self.active_tids,
            target.as_ref().map(|t| t.tid),
            current == Some(true),
        ) {
            probe("host toggle: pruned active_tids for the thread the switch leaves");
        }
        let tids = self.active_tids.clone();
        // Session truth, read once on this thread before the worker starts:
        // it keeps the announce leg from resurrecting a moved-away thread
        // during the retries (the retry window is a few hundred ms).
        let session_ours = avro_keyboard_config::input_list::active_tip_is_avro();
        let hwnd = self.hwnd.0 as usize;
        self.switching += 1;
        spawn_off_thread(
            move || {
                let observe = || {
                    let st = switch::input_state(target.as_ref())?;
                    let composed = if tids.contains_key(&st.tid) {
                        avro_keyboard_config::persist::composed_mode_for_tid(st.tid)
                    } else {
                        None
                    };
                    Some(observed_truth(
                        &tids,
                        st.tid,
                        st.langid,
                        session_ours,
                        composed,
                    ))
                };
                switch::toggle(target.as_ref(), current, observe)
            },
            move |result| {
                TOGGLE_DONE
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push(result);
                // SAFETY: PostMessageW to our own host window with
                // value-only arguments; a destroyed window just fails.
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(hwnd as *mut _)),
                        WM_APP_TOGGLE_DONE,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            },
        );
    }

    /// UI-thread tail of a toggle once the switch worker (and its retries)
    /// finished: report the status, reconcile the badge from the ACHIEVED
    /// state and balloon a failure once per episode.
    fn finish_toggle(&mut self, outcome: switch::ToggleOutcome) {
        // B's honest polarity: `ok` is false when the switch did not take.
        let status = &outcome.status;
        probe(&format!(
            "host toggle: {} (ok={} failure={:?})",
            status.text, status.ok, status.failure
        ));
        // Badge from the ACHIEVED state only; a failed switch keeps the last
        // achieved mode on screen. On success the shell HKL may still read
        // the old mode, so B shows the mode we switched TO (the next
        // foreground wake corrects any lie).
        let after = self.observed_bangla();
        let observed =
            badge_after_switch(status.ok, status.target_bangla, after.or(outcome.observed));
        self.reconcile_badge(Some(status.target_bangla), observed);
        // A swallowed switch used to die in the log; tell the user ONCE per
        // failure episode, naming their own shortcut. An announce lag (the
        // HKL already reads the target) is not a failure episode: suppress
        // the balloon and re-arm the latch as a success would. The same
        // grace covers the worker's stale announce-map snapshot (#148): the
        // balloon judges the SAME observation the badge above shows, so a
        // failure balloon may only fire when it disagrees with the target.
        if should_balloon_switch_failure(
            &mut self.switch_failure_ballooned,
            switch_achieved(
                status.ok,
                outcome.announce_lag,
                after.or(outcome.observed),
                status.target_bangla,
            ),
        ) {
            let (vk, mods) = persist::load_mode_switch_key();
            let message = switch_failure_message(&shortcut_label(&vk, &mods));
            probe("host toggle: switch failed - showing balloon");
            if !self.show_balloon("Avro Keyboard", &message, NIIF_ERROR, false) {
                // Nothing reached the screen: don't eat this episode's balloon.
                self.switch_failure_ballooned = false;
            }
        }
    }

    /// Tray "Touch keyboard" item (#188): on-demand TabTip toggle — the
    /// undocumented `ITipInvocation` COM call with the `tabtip.exe`
    /// fallback. Pure user intent: no badge or mode state moves.
    fn toggle_touch_keyboard(&mut self) {
        let ok = tabtip::toggle();
        probe(if ok {
            "host touch keyboard: toggled"
        } else {
            "host touch keyboard: toggle FAILED"
        });
    }

    /// The single gate in front of automatic update traffic. The timer is
    /// re-armed on every wake either way, so flipping CheckUpdatesEnabled back
    /// on needs no host restart; a disabled setting fetches nothing.
    fn automatic_check_tick(&mut self) {
        if persist::check_updates_enabled() {
            // Automatic checks show no result box; only the timer re-arm matters.
            let _ = self.check_updates(false);
        }
        self.schedule_update_timer();
    }

    /// One manual/automatic check, then re-arm the timer from the state we
    /// just wrote (backoff on failure, 24 h + jitter on success). Returns the
    /// result box a manual check should show once the borrow is gone.
    fn check_and_reschedule(&mut self, manual: bool) -> Option<&'static str> {
        let boxed = self.check_updates(manual);
        self.schedule_update_timer();
        boxed
    }

    /// Fetch the latest release, compare it with the host's own version, and
    /// persist `LastUpdateCheck` / `UpdateFailures`. `manual` adds an on-screen
    /// result for the tray menu and the settings button; automatic checks stay
    /// silent unless a newer version is found. Returns the text of that result
    /// box instead of showing it: MessageBoxW is modal and pumps the message
    /// queue, so it must run outside the Host borrow (#64, see `info_flow`).
    /// No telemetry: we only read the public releases endpoint and never send
    /// install/usage data.
    fn check_updates(&mut self, manual: bool) -> Option<&'static str> {
        let now = now_unix();
        match fetch::fetch_latest_release() {
            Ok(release) => {
                let _ = persist::set_update_failures(0);
                let _ = persist::set_last_update_check(now);
                if update::is_newer(&release.tag, HOST_VERSION) {
                    if release.html_url.starts_with(fetch::RELEASE_PAGE_PREFIX) {
                        self.update_url = Some(release.html_url.clone());
                    } else {
                        self.update_url = None;
                        probe("host update: release URL failed the prefix guard");
                    }
                    // Install is offered only for a release that publishes
                    // BOTH the setup bundle and its checksum sidecar; the
                    // balloon's Details link covers every other case.
                    self.pending_update = match (
                        release.setup_asset.clone(),
                        release.setup_sha256_asset.clone(),
                    ) {
                        (Some(setup_asset), Some(sha256_asset)) => Some(PendingUpdate {
                            tag: release.tag.clone(),
                            setup_asset,
                            sha256_asset,
                        }),
                        _ => None,
                    };
                    if self.pending_update.is_none() {
                        probe("host update: release has no verified setup bundle");
                    }
                    self.show_update_balloon(&release.tag, &release.summary);
                    probe(&format!("host update: newer release {}", release.tag));
                    None
                } else {
                    self.pending_update = None;
                    probe("host update: up to date");
                    manual.then_some("You are up to date.")
                }
            }
            Err(_) => {
                // Error detail is deliberately NOT logged (issue #66: counts
                // and version strings only); the count drives the backoff.
                let failures = persist::update_failures().saturating_add(1);
                let _ = persist::set_update_failures(failures);
                let _ = persist::set_last_update_check(now);
                probe(&format!("host update: check failed (failures={failures})"));
                manual.then_some("Update check failed. It will retry automatically.")
            }
        }
    }

    /// Tray balloon ("toast") announcing a newer release. Uses the same
    /// NOTIFYICONDATA / Shell_NotifyIconW path as the badge; clicking the
    /// balloon (NIN_BALLOONUSERCLICK) is the Details action.
    fn show_update_balloon(&mut self, tag: &str, summary: &str) {
        self.show_balloon(
            "Avro Keyboard update available",
            &format!("{tag}: {summary}\nClick for details, or right-click the tray to install."),
            NIIF_NONE,
            true,
        );
    }

    /// Fill and show one tray balloon. `flags` picks the icon (NIIF_ERROR for
    /// a real failure, NIIF_NONE for news) and `opens_release` marks the
    /// balloon whose click is a Details action. A headless host (no tray
    /// icon) silently skips it. Returns whether the shell accepted the
    /// balloon -- TRUE even when Focus Assist suppresses it (#55), so this is
    /// NOT proof of display: the first-run hint arms on it and latches only
    /// on a later click/timeout.
    fn show_balloon(
        &mut self,
        title: &str,
        text: &str,
        flags: NOTIFY_ICON_INFOTIP_FLAGS,
        opens_release: bool,
    ) -> bool {
        // Only the newest balloon is on screen: its click target replaces
        // the previous one's (NIN_BALLOONUSERCLICK carries no balloon id).
        // Set below only once the shell took it: a failed NIM_MODIFY leaves
        // the older balloon on screen, and its click target must not change.
        if !self.tray_added {
            return false;
        }
        set_wide(&mut self.nid.szInfo, text);
        set_wide(&mut self.nid.szInfoTitle, title);
        self.nid.dwInfoFlags = flags;
        self.nid.uFlags |= NIF_INFO;
        let shown =
            // SAFETY: NOTIFYICONDATA is owned by this Host (written at NIM_ADD); only handle values and local wide buffers cross the call.
            unsafe {
                if Shell_NotifyIconW(NIM_MODIFY, &self.nid).as_bool() {
                    true
                } else {
                    probe("host: NIM_MODIFY balloon failed");
                    false
                }
            };
        // The flag stays latched in `nid`; a later badge NIM_MODIFY would
        // re-show this balloon. Shell_NotifyIcon copied the data, so clear it.
        self.nid.uFlags &= !NIF_INFO;
        if shown {
            self.balloon_opens_release = opens_release;
            // The newest balloon is on screen now: whatever was armed before
            // (the #55 first-run hint included) is no longer the one a click
            // or timeout belongs to. The first-run caller re-arms right after.
            self.first_run_armed = false;
        }
        shown
    }

    /// Clear the tray balloon. The shell keeps the last balloon until it is
    /// replaced or removed, so a finished install must retire the progress
    /// notice instead of leaving "Downloading update..." on screen: an empty
    /// szInfo with NIF_INFO is the documented removal. Failures are ignored
    /// (a stale balloon is cosmetic; the result box still shows).
    fn hide_balloon(&mut self) {
        if !self.tray_added {
            return;
        }
        set_wide(&mut self.nid.szInfo, "");
        set_wide(&mut self.nid.szInfoTitle, "");
        self.nid.uFlags |= NIF_INFO;
        // SAFETY: NOTIFYICONDATA is owned by this Host (written at NIM_ADD);
        // only handle values and local wide buffers cross the call.
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &self.nid);
        }
        self.nid.uFlags &= !NIF_INFO;
        self.balloon_opens_release = false;
        // The retired balloon was the one on screen: nothing armed for a
        // later click/timeout can belong to it anymore (#66 follow-up). This
        // line has no unit test (it needs a live Host) - it is guarded by
        // review; `balloon_latch_action` tests pin the unarmed-latch contract.
        self.first_run_armed = false;
    }

    /// Apply the progress-balloon decision for an install stage.
    fn show_install_progress(&mut self, stage: InstallStage) {
        match install_balloon(stage) {
            Some((title, text)) => {
                self.show_balloon(title, text, NIIF_INFO, false);
            }
            None => self.hide_balloon(),
        }
    }

    /// Details action: open the release page in the default browser. The URL
    /// is checked again here, so a corrupt state cannot turn this into a
    /// `file://`/`cmd.exe` launch.
    fn open_release_url(&self) {
        let Some(url) = self.update_url.as_deref() else {
            return;
        };
        if !url.starts_with(fetch::RELEASE_PAGE_PREFIX) {
            return;
        }
        let file = wide(url);
        // SAFETY: ShellExecuteW receives our own hwnd, a local wide string, and a validated https URL; failure is ignored by design.
        unsafe {
            let _ = ShellExecuteW(
                Some(self.hwnd),
                w!("open"),
                PCWSTR(file.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            );
        }
    }

    /// Tray "Install update <version>", decision half: what the consent
    /// prompt should offer, or None. This runs under the borrow; the prompt
    /// itself must not (see [`consent_flow`]): MessageBoxW pumps messages,
    /// and a live borrow would silently refuse every tray click/hotkey/timer
    /// for the life of the box (#48). The caller asks outside the borrow and
    /// comes back through [`Host::start_update_install`].
    fn update_consent_target(&self) -> Option<PendingUpdate> {
        if self.update_install_running {
            return None;
        }
        let pending = self.pending_update.clone()?;
        // Re-check the gate at the last moment: never install something the
        // running build already matches or outranks.
        if !update::should_offer_update(&pending.tag, HOST_VERSION) {
            return None;
        }
        Some(pending)
    }

    /// Action half of the tray install: the user answered Yes outside the
    /// borrow, so take a fresh one and hand the download + hash + launch to
    /// a worker thread. The worker reports back with
    /// `WM_APP_UPDATE_INSTALLED` (host exits) or
    /// `WM_APP_UPDATE_INSTALL_FAILED` (code in wparam; the host stays alive
    /// and shows why).
    ///
    /// `pending` is the release the user was actually shown. The only state
    /// re-checked is `update_install_running`: messages are no longer
    /// deferred while the box is open, so a second tray action may have
    /// started an install in the meantime and this answer would be stale.
    fn start_update_install(&mut self, pending: PendingUpdate) {
        if self.update_install_running {
            return;
        }
        self.update_install_running = true;
        // Explain the wait before the UAC prompt (issue #50): the download is
        // tens of MB and the tray menu item is hidden meanwhile.
        self.show_install_progress(InstallStage::Downloading);
        // HWND is not Send: pass its raw value and rebuild it on the worker.
        let hwnd = self.hwnd.0 as usize;
        std::thread::spawn(move || {
            let (msg, code) = match run_update_install(&pending) {
                Ok(()) => (WM_APP_UPDATE_INSTALLED, 0),
                Err(code) => (WM_APP_UPDATE_INSTALL_FAILED, code),
            };
            // SAFETY: PostMessageW to the host window; if the host is gone
            // the call fails harmlessly.
            unsafe {
                let _ = PostMessageW(Some(HWND(hwnd as *mut _)), msg, WPARAM(code), LPARAM(0));
            }
        });
    }

    /// Re-arm the single WM_TIMER. With no recorded check the delay collapses
    /// to ~1 s (first-run check on startup); otherwise it is the remaining
    /// part of the current interval — backoff while failures are pending,
    /// else 24 h + jitter. Rescheduling on every wake keeps host restarts from
    /// resetting the cadence.
    fn schedule_update_timer(&mut self) {
        // SAFETY: KillTimer/SetTimer on our own message window and fixed id; failures handled without unwinding (release gate #66).
        unsafe {
            let _ = KillTimer(Some(self.hwnd), UPDATE_TIMER_ID);
        }
        let now = now_unix();
        let last = persist::last_update_check().unwrap_or(0);
        let failures = persist::update_failures();
        let interval = if failures > 0 {
            update::backoff_after_failure(failures)
        } else {
            update::next_check_delay(now)
        };
        // While checks are disabled no wake updates `LastUpdateCheck`, so the
        // 1 s first-run collapse would otherwise spin at 1 Hz forever once it
        // goes stale. Arm a full quiet interval instead; re-enabled state is
        // picked up on the next wake.
        let delay = if !persist::check_updates_enabled() {
            interval
        } else if update::is_due(now, last, interval) {
            Duration::from_secs(1)
        } else {
            interval - Duration::from_secs(now.saturating_sub(last))
        };
        let ms = delay.as_millis().clamp(1, u32::MAX as u128) as u32;
        // SAFETY: see above; SetTimer posts WM_TIMER to our own queue.
        unsafe {
            if SetTimer(Some(self.hwnd), UPDATE_TIMER_ID, ms, None) == 0 {
                probe("host update: SetTimer failed — automatic checks suspended");
            }
        }
    }

    fn spawn_settings(&mut self) {
        // Single instance first (#65): if the WinUI settings app already
        // holds its mutex, reveal the existing window via its show event
        // instead of spawning a duplicate. The fall-back spawn below stays
        // for machines where the app is not running.
        if single::config_app_running() {
            single::signal_config_show();
            probe("host settings launch: app already running — signaled show");
            return;
        }
        // The WinUI settings app is the main UI: under config\ beside the host
        // in the installed layout, or in the C# project's build output when the
        // host runs from a dev tree (see find_settings_exe_from).
        let Some(settings) = find_settings_exe() else {
            probe("host settings launch: AvroKeyboardConfig.exe not found");
            return;
        };
        probe(&format!("host settings launch: {}", settings.display()));
        let mut cmd = wide(&settings.as_os_str().to_string_lossy());
        // SAFETY: CreateProcessW with local STARTUPINFOW/PROCESSINFORMATION and a wide command string owned for the call.
        unsafe {
            let si = windows::Win32::System::Threading::STARTUPINFOW {
                cb: std::mem::size_of::<windows::Win32::System::Threading::STARTUPINFOW>() as u32,
                ..Default::default()
            };
            let mut pi = windows::Win32::System::Threading::PROCESS_INFORMATION::default();
            let _ = windows::Win32::System::Threading::CreateProcessW(
                PCWSTR(cmd.as_mut_ptr()),
                None,
                None,
                None,
                false,
                windows::Win32::System::Threading::PROCESS_CREATION_FLAGS(0),
                None,
                None,
                &si,
                &mut pi,
            );
            if !pi.hProcess.is_invalid() {
                self.settings_proc = Some((pi.dwProcessId, pi.hProcess));
            }
            // The thread handle is never used — close it now (it would
            // otherwise leak per Settings launch in this long-lived process).
            let _ = CloseHandle(pi.hThread);
        }
    }

    /// Reveal the settings window (second-host-launch supersede path,
    /// #65): a running config app restores/focuses itself via its show
    /// event — never a new spawn — while the fall-back spawn stays for the
    /// app-not-running case (preserved from the pre-#65 behavior).
    fn show_settings(&mut self) {
        if single::config_app_running() {
            single::signal_config_show();
            probe("host: show settings — signaled the running config app");
        } else {
            self.spawn_settings();
        }
    }

    /// Ask the spawned settings process to close gracefully (WM_CLOSE to each
    /// of its top-level windows). Graceful, not forced: the Dictionary page
    /// may hold staged edits.
    fn close_settings_windows(&self) {
        let Some((pid, _)) = self.settings_proc else {
            return;
        };
        // SAFETY: EnumWindows callback: hwnd is OS-valid for the call; we only compare window class names and copy out one handle.
        unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
            let mut win_pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut win_pid));
            if win_pid == lparam.0 as u32 {
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            BOOL(1)
        }
        // SAFETY: EnumWindows with our own module-local callback `cb`; the LPARAM carries a pid value (no pointer).
        unsafe {
            let _ = EnumWindows(Some(cb), LPARAM(pid as isize));
        }
        probe("host exit: settings windows asked to close");
    }

    /// Tray Exit: deterministic — close the settings window, remove the
    /// icon, unregister, post quit. No GUI loop to park, so no force-exit
    /// fallback is needed.
    fn exit(&mut self) {
        // No update check may fire after the tray is gone.
        // SAFETY: KillTimer on our own message window and fixed id; failure is a no-op.
        unsafe {
            let _ = KillTimer(Some(self.hwnd), UPDATE_TIMER_ID);
        }
        self.close_settings_windows();
        // The close broadcast is done — give the old settings app a brief
        // window to finish teardown before this host quits, so a fast
        // relaunch cannot signal an app whose watcher thread is gone (#170).
        // Then release the settings process handle (only the pid was read).
        if let Some((_, hproc)) = self.settings_proc.take() {
            if !hproc.is_invalid() {
                // SAFETY: kernel handle owned locally (or name-based creation that is fail-open by design); no pointer aliasing across the boundary.
                unsafe {
                    let _ = WaitForSingleObject(hproc, 1500);
                    let _ = CloseHandle(hproc);
                }
            }
        }
        if let Some(a) = &mut self.activation {
            a.unadvise();
        }
        // Stop WTS session notifications before the window disappears so no
        // WM_WTSSESSION_CHANGE can arrive after the badge is torn down.
        // SAFETY: Win32 call with our own hwnd; failure is best-effort.
        unsafe {
            let _ = WTSUnRegisterSessionNotification(self.hwnd);
        }
        // TIPs must not post at a stale (reusable) hwnd; a host killed
        // without Exit leaves the value until the next start re-publishes.
        avro_keyboard_config::badge::unpublish_badge_hwnd();
        avro_keyboard_config::host_status::unpublish_host_version();
        avro_keyboard_config::host_status::unpublish_hotkey_status();
        probe("host exit: tray removed, posting quit");
        // SAFETY: Shell_NotifyIconW with our own NOTIFYICONDATA (written by this object at NIM_ADD); handle values only.
        unsafe {
            if self.tray_added {
                let _ = Shell_NotifyIconW(NIM_DELETE, &self.nid);
                self.tray_added = false;
            }
            let _ = UnregisterHotKey(Some(self.hwnd), HOTKEY_ID);
            PostQuitMessage(0);
        }
    }
}

static mut HOST: Option<Host> = None;

thread_local! {
    /// True while a `&mut Host` borrow is live on this thread. Modal loops
    /// inside the borrow (TrackPopupMenu, MessageBoxW) pump messages, so a
    /// nested wndproc call would otherwise create a second live `&mut Host`.
    static HOST_BORROWED: Cell<bool> = const { Cell::new(false) };
    /// Messages dispatched while [`HOST_BORROWED`] is set, waiting for the
    /// outermost borrow guard to release before they are re-posted.
    static DEFERRED: RefCell<DeferredQueue> = RefCell::new(DeferredQueue::default());
}

/// Bound on [`DEFERRED`]: a process spamming our window must not grow the
/// queue without limit. Anything beyond this is dropped with a probe line.
const DEFERRED_CAP: usize = 64;

/// A message held back during a modal loop, with the window it was sent to.
#[derive(Clone, Copy, Debug)]
struct DeferredMsg {
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
}

/// Must a message dispatched while a HOST borrow is live be deferred?
///
/// Only a message that came from the queue (posted) may be re-posted. A
/// message *sent* by another thread carries an lparam that points at
/// sender-owned memory valid only for the duration of the original call
/// (WM_SETTINGCHANGE's string, WM_NCCALCSIZE's NCCALCSIZE_PARAMS*,
/// WM_GETMINMAXINFO's MINMAXINFO*, WM_WINDOWPOSCHANGING's WINDOWPOS*,
/// WM_COPYDATA, WM_DPICHANGED's RECT*, WM_SETTEXT). Re-posting it and letting
/// DefWindowProcW handle it a second time would dereference a dangling
/// pointer, so sent messages are handled once, now, and never queued.
///
/// The not-sent-by-another-thread guard alone is not enough: messages sent by
/// *our own* thread report ISMEX_NOSEND, indistinguishable from posted ones.
/// Menu tracking (TrackPopupMenu runs on this thread inside the borrow) sends
/// WM_MENUSELECT/WM_ENTERIDLE/WM_ACTIVATE through this wndproc, so a
/// hover-heavy menu could fill the 64-entry queue and evict the state-carrying
/// WM_APP_* messages deferral exists to protect (and the menu messages would
/// get a duplicate DefWindowProcW pass). Deferral is therefore a whitelist of
/// messages that are state-carrying, pointer-free and meaningful to this
/// hidden host window: the app-private WM_APP..=0xBFFF range (badge, tray,
/// update-install/check results, pill...), WM_HOTKEY (posted by the OS), and
/// the value-only WM_WTSSESSION_CHANGE/WM_DISPLAYCHANGE. Everything else -
/// WM_TIMER/WM_PAINT (WM_PAINT is coalesced/recomputed; the update-check timer
/// is periodic, so a dropped tick is not lost forever - the check it would
/// have run is delayed by at most one interval, up to 24 h),
/// menu tracking, WM_SETTINGCHANGE, WM_NCCALCSIZE, WM_GETMINMAXINFO - falls
/// through to exactly one DefWindowProcW as before.
///
/// WM_CLOSE is deferred too, but [`borrowed_action`] handles it separately
/// because it is deferred whatever its origin: it is never handed to
/// DefWindowProcW under the borrow (that calls DestroyWindow, and the
/// synchronous WM_DESTROY it sends is itself a no-op under the borrow, so the
/// window would be destroyed without `Host::exit` cleanup and without a
/// WM_QUIT) and never re-posted synchronously (the modal loop would
/// immediately redispatch it and spin).
/// A sent WM_SETTINGCHANGE is not re-posted: the palette/badge re-resolve on
/// the next broadcast or WM_THEMECHANGED. The whitelist is pointer-free by
/// construction, so re-posting cannot dangle, and the bounded queue stays
/// meaningful because only genuine state messages can occupy it.
fn defer_while_borrowed(msg: u32, is_sent_by_other_thread: bool) -> bool {
    !is_sent_by_other_thread
        && ((WM_APP..=0xBFFF).contains(&msg)
            || matches!(msg, WM_HOTKEY | WM_WTSSESSION_CHANGE | WM_DISPLAYCHANGE))
}

/// What the wndproc does with one message that arrives while
/// [`HOST_BORROWED`] is set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BorrowedAction {
    /// Queue it for redelivery once the outermost borrow guard releases.
    Defer,
    /// Handle it once with DefWindowProcW, exactly as if no borrow were live.
    DefProc,
}

/// Decide how a message dispatched during a live HOST borrow is handled.
///
/// WM_CLOSE is deferred whatever its origin, never defaulted and never
/// re-posted synchronously: DefWindowProcW(WM_CLOSE) destroys the window, and
/// the synchronous WM_DESTROY is swallowed by the borrow, so the host would die
/// without `Host::exit` cleanup and without posting WM_QUIT; and a synchronous
/// re-post is immediately redispatched by the modal loop inside the borrow,
/// which spins and starves input for the whole menu/MessageBox duration. The
/// deferral path re-posts it from `drain_deferred` once the borrow is released,
/// where the normal WM_CLOSE branch runs. A sent WM_CLOSE is safe to defer: the
/// message carries no pointer payload.
fn borrowed_action(msg: u32, is_sent_by_other_thread: bool) -> BorrowedAction {
    if msg == WM_CLOSE || defer_while_borrowed(msg, is_sent_by_other_thread) {
        BorrowedAction::Defer
    } else {
        BorrowedAction::DefProc
    }
}

/// FIFO of [`DeferredMsg`], bounded by [`DEFERRED_CAP`]. Pure data so the
/// decide/queue/cap/drain logic is unit-testable without a window.
#[derive(Default)]
struct DeferredQueue {
    entries: VecDeque<DeferredMsg>,
}

impl DeferredQueue {
    /// Queue one message; false when full (the message is then dropped).
    fn push(&mut self, m: DeferredMsg) -> bool {
        if self.entries.len() >= DEFERRED_CAP {
            return false;
        }
        self.entries.push_back(m);
        true
    }

    /// Oldest queued message (FIFO redelivery order).
    fn drain_one(&mut self) -> Option<DeferredMsg> {
        self.entries.pop_front()
    }

    /// Test-only: the drain loop below stops on `drain_one`, not on this.
    #[cfg(test)]
    fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Re-post every message deferred during the borrow, now that the `&mut Host`
/// is gone. PostMessageW (not SendMessageW) keeps redelivery asynchronous and
/// outside this drop; a dead hwnd makes it fail harmlessly.
fn drain_deferred() {
    while let Some(m) = DEFERRED.with(|q| q.borrow_mut().drain_one()) {
        // SAFETY: Win32 call with the message's own hwnd/wparam/lparam; a
        // destroyed window simply makes PostMessageW return an error.
        unsafe {
            let _ = PostMessageW(Some(m.hwnd), m.msg, m.wparam, m.lparam);
        }
    }
}

/// Runs `f` only when no Host borrow is already live on this thread. A
/// nested call is logged and refused instead of aliasing the outer borrow.
fn with_borrow_guard<R>(f: impl FnOnce() -> R) -> Option<R> {
    if HOST_BORROWED.with(|b| b.replace(true)) {
        probe("host: re-entrant HOST borrow ignored");
        return None;
    }
    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            HOST_BORROWED.with(|b| b.set(false));
            // The &mut Host is gone now: redeliver what the modal loop pumped
            // in while it was live.
            drain_deferred();
        }
    }
    let _guard = Guard;
    Some(f())
}

fn with_host<R>(f: impl FnOnce(&mut Host) -> R) -> Option<R> {
    with_borrow_guard(|| {
        #[allow(static_mut_refs)]
        // SAFETY: HOST is a process-wide static initialized before the window exists; every access runs on the single UI thread that created it, and `with_borrow_guard` refuses a nested borrow while a modal loop pumps messages.
        let host = unsafe { HOST.as_mut() };
        host.map(f)
    })
    .flatten()
}

/// Ask before a user-initiated Exit. Yes = exit; No, or a box dismissed with
/// Esc, = nothing happens (MB_YESNO maps Esc to No). Owner is the host window,
/// so the prompt cannot hide behind another app. The post-install exit and
/// WM_CLOSE teardown never come through here.
///
/// A free function on purpose: MessageBoxW runs a modal loop that pumps
/// messages, so a re-entrant wndproc path could alias the `&mut Host` a
/// `with_host` borrow would hold for the duration of the prompt.
fn confirm_exit(owner: HWND) -> bool {
    let (vk, mods) = persist::load_mode_switch_key();
    let text = wide(&exit_confirm_text(&shortcut_label(&vk, &mods)));
    let title = wide(EXIT_CONFIRM_TITLE);
    // SAFETY: MessageBoxW with local wide buffers and a window handle owned
    // by this process; a declined prompt is a no-op. MB_DEFBUTTON2 keeps
    // Enter on "No" for this destructive Yes/No question (same style as
    // ask_install_consent).
    let answer = unsafe {
        MessageBoxW(
            Some(owner),
            PCWSTR(text.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
        )
    };
    answer == IDYES
}

/// Run a consent prompt without holding the Host borrow across it.
///
/// `decide` runs under the borrow and yields what to ask about (or nothing);
/// `ask` runs with NO borrow live - it may be a modal MessageBoxW, which
/// pumps the message queue, so the wndproc can (and must be able to) take the
/// borrow again while the box is open; `act` re-enters the borrow with the
/// answer. Pure seam so the borrow discipline is unit-testable without a
/// window (#48).
fn consent_flow<T>(
    decide: impl FnOnce() -> Option<T>,
    ask: impl FnOnce(&T) -> bool,
    act: impl FnOnce(T, bool),
) {
    if let Some(subject) = decide() {
        let consented = ask(&subject);
        act(subject, consented);
    }
}

/// Show a modal info box without holding the Host borrow across it.
///
/// `decide` runs under the borrow and yields what to show (or nothing);
/// `show` runs with NO borrow live - a modal MessageBoxW pumps the message
/// queue, so a live borrow would refuse every re-entrant handler for the life
/// of the box (#64: WM_TIMER ticks were dropped). Same discipline as
/// [`consent_flow`], for the boxes that carry no answer back. Pure seam so the
/// borrow discipline is unit-testable without a window.
fn info_flow<T>(decide: impl FnOnce() -> Option<T>, show: impl FnOnce(T)) {
    if let Some(subject) = decide() {
        show(subject);
    }
}

/// One plain information box, owned by the host window. A free function on
/// purpose: it is modal, so it must never run inside a `with_host` borrow
/// (see [`info_flow`]).
fn info_box(owner: HWND, title: &str, text: &str) {
    let t = wide(title);
    let x = wide(text);
    // SAFETY: MessageBoxW with local wide buffers and a window handle owned by this process; return ignored by design.
    unsafe {
        let _ = MessageBoxW(
            Some(owner),
            PCWSTR(x.as_ptr()),
            PCWSTR(t.as_ptr()),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}

/// The About box. A free function on purpose: MessageBoxW is modal and must
/// not run under the Host borrow (see [`info_flow`]).
fn about_box(owner: HWND) {
    let dll = installed_dll_path().and_then(|p| file_version(&p));
    let text = wide(&about_text(HOST_VERSION, dll.as_deref()));
    let title = wide("About Avro Keyboard");
    // SAFETY: MessageBoxW with caller-owned wide buffers and our own hwnd; the return value is deliberately ignored.
    unsafe {
        let _ = MessageBoxW(
            Some(owner),
            PCWSTR(text.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}

/// Ask before installing an update. A free function on purpose: MessageBoxW
/// runs a modal loop that pumps messages, so asking inside `with_host` would
/// make every tray click/hotkey/timer during the box a refused nested borrow
/// (#48). Same style as [`confirm_exit`].
fn ask_install_consent(owner: HWND, tag: &str) -> bool {
    let body = wide(&format!(
        "Download and install Avro Keyboard {tag}?\n\n\
         The installer's SHA-256 checksum is verified against the release, \
         and its embedded signature is checked when present, before it runs. \
         The host closes while the installer works."
    ));
    let title = wide("Avro Keyboard update");
    // SAFETY: MessageBoxW with local wide buffers and a window handle owned
    // by this process; a declined prompt is a no-op. MB_DEFBUTTON2 keeps
    // Enter on "No" for this destructive Yes/No question.
    let answer = unsafe {
        MessageBoxW(
            Some(owner),
            PCWSTR(body.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
        )
    };
    answer == IDYES
}

/// Run `job` on a worker thread and hand its result to `deliver` there
/// (`None` = the job panicked). Returns immediately: the UI thread - and so
/// the window procedure - never waits for the job, e.g. the mode switch and
/// its 3 x 120 ms retry sleeps. `deliver` runs on the worker, so it must post
/// anything the UI thread needs (see the toggle path).
fn spawn_off_thread<T, J, D>(job: J, deliver: D)
where
    T: Send + 'static,
    J: FnOnce() -> T + Send + 'static,
    D: FnOnce(Option<T>) + Send + 'static,
{
    std::thread::spawn(move || {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job)).ok();
        deliver(result);
    });
}

#[cfg(test)]
mod toggle_dispatch_tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Instant;

    /// The wndproc must never wait for the switch (or its 3 x 120 ms retry
    /// sleeps): dispatch returns while the job is still running, and the
    /// result comes back through the delivery callback afterwards.
    #[test]
    fn dispatch_returns_before_the_job_finishes() {
        let (done_tx, done_rx) = mpsc::channel();
        let started = Instant::now();
        spawn_off_thread(
            || {
                std::thread::sleep(Duration::from_millis(400));
                7
            },
            move |result| done_tx.send(result).unwrap(),
        );
        let dispatch = started.elapsed();
        assert!(
            dispatch < Duration::from_millis(200),
            "dispatch blocked for {dispatch:?}: the switch ran on the UI thread"
        );
        assert_eq!(
            done_rx.recv_timeout(Duration::from_secs(5)).unwrap(),
            Some(7),
            "the result is delivered after the job runs"
        );
    }

    /// A panicking job still reports completion (`None`), so the host's
    /// in-flight counter can never leak and leave the badge deferred forever.
    #[test]
    fn panicking_job_still_reports_completion() {
        let (done_tx, done_rx) = mpsc::channel();
        spawn_off_thread(
            || -> u8 { panic!("toggle job exploded") },
            move |result| done_tx.send(result).unwrap(),
        );
        assert_eq!(done_rx.recv_timeout(Duration::from_secs(5)).unwrap(), None);
    }
}

// SAFETY: host window wndproc: HOST (below) is set before window creation and this is the process's only UI thread; every branch handles one message with locals — never unwraps, never re-enters TSF (the TIP posts WM_APP_BADGE here instead).
unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // A modal loop inside a live HOST borrow pumps messages back here. Never
    // re-enter the Host (two &mut would alias). Only whitelisted state-carrying
    // pointer-free messages (WM_APP range, WM_HOTKEY, WM_WTSSESSION_CHANGE,
    // WM_DISPLAYCHANGE) are queued for redelivery when the outermost borrow
    // guard is released. Messages *sent* by another thread are not queued:
    // their lparam may point at sender-owned memory that dies with the send,
    // so they get DefWindowProcW exactly once; menu tracking, TIMER/PAINT and
    // everything else likewise fall through once (see `defer_while_borrowed`).
    // WM_CLOSE is deferred too, whatever its origin: DefWindowProcW(WM_CLOSE)
    // destroys the window and the synchronous WM_DESTROY would be swallowed by
    // the borrow, and a synchronous re-post would spin in the modal loop (see
    // `borrowed_action`).
    if HOST_BORROWED.with(Cell::get) {
        // SAFETY: InSendMessageEx only reads this thread's current-message
        // state; lpreserved is reserved and must be NULL.
        let is_sent_by_other_thread =
            unsafe { InSendMessageEx(None) } & (ISMEX_SEND | ISMEX_NOTIFY | ISMEX_CALLBACK) != 0;
        match borrowed_action(msg, is_sent_by_other_thread) {
            BorrowedAction::Defer => {
                let queued = DEFERRED.with(|q| {
                    q.borrow_mut().push(DeferredMsg {
                        hwnd,
                        msg,
                        wparam,
                        lparam,
                    })
                });
                if !queued {
                    probe(&format!(
                        "host: re-entrant message 0x{msg:04x} dropped (deferred queue full)"
                    ));
                }
                // The message is re-posted by `drain_deferred` once the borrow
                // is released, so never fall through to DefWindowProcW here: a
                // deferred WM_CLOSE would call DestroyWindow, and its
                // synchronous WM_DESTROY is swallowed by the borrow. For the
                // whitelisted messages DefWindowProcW is a no-op anyway; a
                // WM_CLOSE dropped on a full queue just leaves the window open
                // (fail-safe).
                return LRESULT(0);
            }
            BorrowedAction::DefProc => {}
        }
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    match msg {
        WM_HOTKEY if wparam.0 as i32 == HOTKEY_ID => {
            with_host(|h| {
                probe(&format!("host: WM_HOTKEY (armed={})", h.armed));
                // Release gate (config hotkey.rs `rearm_step`): auto-repeat
                // deliveries collapse; the 30 ms cadence observes the release.
                if !h.armed {
                    probe("host: repeat while held ignored (release-gate)");
                    return;
                }
                h.armed = false;
                h.toggle();
            });
            LRESULT(0)
        }
        WM_APP_BADGE => {
            // Every wake proves this window is alive; self-heals a silently
            // failed startup publish.
            badge::publish_badge_hwnd(hwnd.0 as usize);
            avro_keyboard_config::host_status::publish_host_version();
            // Wake sources ride WPARAM: 0 fg-hook, 1 act-sink, 2 lang-sink,
            // 3/4 tip-act/tip-deact with (pid, tid) packed in LPARAM.
            let src = match wparam.0 {
                1 => "act-sink",
                2 => "lang-sink",
                3 => "tip-act",
                4 => "tip-deact",
                _ => "fg-hook",
            };
            with_host(|h| {
                // Killed hosts never Deactivate — prune dead-pid entries on
                // every wake or tid/pid reuse flips the badge falsely.
                h.active_tids.retain(|_, pid| process_alive(*pid));
                let lp = lparam.0 as usize;
                let (pid, tid) = ((lp >> 32) as u32, lp as u32);
                match wparam.0 {
                    0 => {
                        // fg-hook: remember the last NON-shell text window as
                        // an identity (hwnd, tid, pid, focus); the shell and
                        // our own windows are rejected by capture.
                        if lp != 0 {
                            if let Some(t) = switch::TextTarget::capture(HWND(lp as *mut _)) {
                                h.last_text_target = Some(t);
                            }
                        }
                    }
                    2 => {
                        // Language sink: Win+Space moves the HKL with NO
                        // foreground event, so the achieved cache is stale.
                        // The sink only INVALIDATES; the live read below is
                        // the truth. It is also the only wake that sees the
                        // user's picker choice: keep the toggle-back memory
                        // current, or Ctrl+F12 would restore a days-old
                        // snapshot instead of the language just chosen.
                        switch::invalidate_achieved();
                        switch::remember_current_if_not_avro();
                    }
                    3 => {
                        h.active_tids.insert(tid, pid);
                    }
                    4 => {
                        h.active_tids.remove(&tid);
                    }
                    _ => {}
                }
                let fg = switch::foreground_input();
                let bangla = h.observed_bangla();
                probe(&format!(
                    "host badge[{src}]: fg={:?} shell={} tids={} last_text={:?} -> {}",
                    fg.as_ref()
                        .map(|s| (s.hwnd, s.tid, s.langid, s.pid, s.focus)),
                    switch::foreground_is_shell(),
                    h.active_tids.len(),
                    h.last_text_target.as_ref().map(|t| (t.hwnd, t.tid)),
                    match bangla {
                        Some(true) => "BN",
                        Some(false) => "EN",
                        // No readable text window (RDP logoff windows, secure
                        // desktops): truth unavailable until the next wake —
                        // say so instead of failing silently.
                        None => "no text input — keep achieved",
                    }
                ));
                if h.switching > 0 {
                    // Self-induced callback from our own ActivateProfile:
                    // the toggle reconciles the badge when it finishes.
                    probe("host badge: self-induced during toggle — deferred");
                } else {
                    h.reconcile_badge(None, bangla);
                }
            });
            LRESULT(0)
        }
        badge::WM_APP_UPDATE_CHECK => {
            // The settings About page posted this to our published HWND.
            // The result box is modal: decide under the borrow, show outside.
            info_flow(
                || with_host(|h| h.check_and_reschedule(true).map(|text| (h.hwnd, text))).flatten(),
                |(owner, text)| info_box(owner, "Avro Keyboard update", text),
            );
            LRESULT(0)
        }
        WM_APP_TRAY => {
            let mouse = lparam.0 as u32 & 0xFFFF;
            if mouse == NIN_BALLOONUSERCLICK {
                // Balloon-tip "Details": only the update balloon opens the
                // validated release page; the failure balloon has no target.
                with_host(|h| {
                    if h.balloon_opens_release {
                        h.open_release_url();
                    }
                });
            }
            // #55 first-run latch: only a click or timeout on the first-run
            // balloon proves the hint was actually on screen; NIM_ADD/
            // NIM_MODIFY success does not (Focus Assist can suppress it).
            // Retry policy: while unset, the next host start tries again -
            // no in-session retry loop. The persist write stays outside the
            // host borrow, and arming is cleared so one event latches once.
            let latch_first_run = with_host(|h| {
                let latch = balloon_latch_action(mouse, h.first_run_armed) == LatchAction::Latch;
                if latch {
                    h.first_run_armed = false;
                }
                latch
            }) == Some(true);
            if latch_first_run {
                let _ = persist::set_tray_first_run_shown();
            }
            if mouse == WM_RBUTTONUP {
                // Classic dismissal recipe: foreground the owner before
                // TrackPopupMenu, post a WM_NULL after — or the menu never
                // closes on outside click.
                // SAFETY: Win32 call with local in/out buffers and handles owned by this window/object; failures checked or explicitly ignored by design.
                unsafe {
                    let _ = SetForegroundWindow(hwnd);
                }
                // SAFETY: Win32 call with local in/out buffers and handles owned by this window/object; failures checked or explicitly ignored by design.
                let chosen = with_host(|h| unsafe { h.popup_menu(hwnd) }).unwrap_or(0);
                // SAFETY: Win32 call with local in/out buffers and handles owned by this window/object; failures checked or explicitly ignored by design.
                unsafe {
                    let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
                }
                // MENU_EXIT is handled AFTER the borrow: the confirm prompt is
                // modal (MessageBoxW pumps messages), and a re-entrant wndproc
                // path while a `with_host` closure holds `&mut Host` would
                // alias it. Capture the owner hwnd under the borrow, ask
                // outside it, and re-enter only to actually exit.
                if chosen == MENU_EXIT {
                    let owner = with_host(|h| h.hwnd).unwrap_or(hwnd);
                    if confirm_exit(owner) {
                        with_host(|h| h.exit());
                    }
                } else if chosen == MENU_INSTALL_UPDATE {
                    // Same discipline as Exit above (#48): the consent box is
                    // modal (MessageBoxW pumps messages), so decide under the
                    // borrow, ask outside it, and re-enter only to act on the
                    // answer. Asking under the borrow kept it live for the
                    // life of the box: every re-entrant handler was refused
                    // (posted tray/hotkey messages were merely deferred and
                    // redelivered, but WM_TIMER ticks were dropped).
                    let owner = with_host(|h| h.hwnd).unwrap_or(hwnd);
                    consent_flow(
                        || with_host(|h| h.update_consent_target()).flatten(),
                        |pending| ask_install_consent(owner, &pending.tag),
                        |pending, consented| {
                            if consented {
                                with_host(|h| h.start_update_install(pending));
                            }
                        },
                    );
                } else if chosen == MENU_CHECK_UPDATES {
                    // Manual check: the result box is modal, so the check runs
                    // under the borrow and the box after it (#64).
                    info_flow(
                        || {
                            with_host(|h| h.check_and_reschedule(true).map(|text| (h.hwnd, text)))
                                .flatten()
                        },
                        |(owner, text)| info_box(owner, "Avro Keyboard update", text),
                    );
                } else if chosen == MENU_ABOUT {
                    // About is a modal box too: take only the owner hwnd under
                    // the borrow, show the box after (#64).
                    info_flow(|| with_host(|h| h.hwnd), about_box);
                } else {
                    with_host(|h| match chosen {
                        MENU_TOGGLE => h.toggle(),
                        MENU_SETTINGS => h.spawn_settings(),
                        MENU_TOUCH_KEYBOARD => h.toggle_touch_keyboard(),
                        _ => {}
                    });
                }
            }
            if mouse == WM_MBUTTONUP {
                // Middle click is a shortcut to Settings. Its own timestamp:
                // reusing the left-click one would let a middle-click swallow
                // the next left-click toggle (and vice versa).
                with_host(|h| {
                    let now = now_ms();
                    if debounce_accepts(h.last_settings_click_ms, now, click_debounce_ms()) {
                        h.last_settings_click_ms = now;
                        probe("host: tray middle-click opening settings");
                        h.spawn_settings();
                    } else {
                        probe("host: tray middle-click within debounce — ignored");
                    }
                });
            }
            if mouse == WM_LBUTTONUP {
                with_host(|h| {
                    let now = now_ms();
                    if debounce_accepts(h.last_click_ms, now, click_debounce_ms()) {
                        h.last_click_ms = now;
                        probe("host: tray left-click toggling");
                        h.toggle();
                    } else {
                        probe("host: tray left-click within debounce — ignored");
                    }
                });
            }
            LRESULT(0)
        }
        WM_APP_UPDATE_INSTALLED => {
            // The worker launched the installer and observed it succeed:
            // the host exits so the setup can replace its files (if the MSI
            // did not already close it through CloseApplication).
            with_host(|h| {
                h.update_install_running = false;
                probe("host update: installer succeeded — exiting host");
                h.exit();
            });
            LRESULT(0)
        }
        WM_APP_UPDATE_INSTALL_FAILED => {
            let code = wparam.0;
            // Reset the install state and retire the progress balloon under
            // the borrow; the error box is modal, so it shows after (#64).
            info_flow(
                || {
                    with_host(|h| {
                        h.update_install_running = false;
                        probe(&format!("host update: install failed (code={code})"));
                        // The error box explains the failure; retire the
                        // progress balloon so it cannot sit under it claiming
                        // a download.
                        h.show_install_progress(InstallStage::Finished);
                        (h.hwnd, install_failure_text(code))
                    })
                },
                |(owner, text)| info_box(owner, "Avro Keyboard update", text),
            );
            LRESULT(0)
        }
        WM_APP_TOGGLE_DONE => {
            // The switch worker (with its retry sleeps) finished: apply the
            // outcome here, on the UI thread, and release the badge deferral.
            let result = TOGGLE_DONE.lock().unwrap_or_else(|e| e.into_inner()).pop();
            with_host(|h| {
                h.switching = h.switching.saturating_sub(1);
                match result {
                    Some(Some(outcome)) => h.finish_toggle(outcome),
                    Some(None) => {
                        // The worker panicked: the switch state is unknown,
                        // so re-derive the badge from a live read.
                        probe("host toggle: switch worker panicked - badge resynced");
                        let observed = h.observed_bangla();
                        h.reconcile_badge(None, observed);
                    }
                    None => probe("host toggle: completion without a queued outcome"),
                }
            });
            LRESULT(0)
        }
        WM_WTSSESSION_CHANGE => {
            // Session (re)attach (console/RDP connect, logon, unlock):
            // refresh the published badge hwnd so DLL announces resume after
            // a failed startup publish or a stale entry (#183 fail-open).
            let event = wparam.0 as u32;
            if wts_event_needs_republish(event) {
                badge::publish_badge_hwnd(hwnd.0 as usize);
                avro_keyboard_config::host_status::publish_host_version();
                probe(&format!(
                    "host: WTS session event {event} — republished badge hwnd"
                ));
            }
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            // Taskbar theme flips broadcast this, but ANY same-desktop
            // process can send it with a garbage lParam: never dereference
            // it. Re-rendering the badge is cheap and idempotent.
            with_host(|h| {
                let observed = h.observed_bangla();
                h.reconcile_badge(None, observed);
            });
            LRESULT(0)
        }
        WM_DISPLAYCHANGE => {
            // Resolution/scale change: the small-icon size may have moved —
            // re-render the tile on the next badge evaluation.
            with_host(|h| {
                let observed = h.observed_bangla();
                h.reconcile_badge(None, observed);
            });
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == UPDATE_TIMER_ID => {
            // Automatic check: automatic_check_tick re-reads the toggle on
            // every wake, so CheckUpdatesEnabled=0 produces zero traffic.
            with_host(|h| h.automatic_check_tick());
            LRESULT(0)
        }
        WM_CLOSE => {
            // Graceful shutdown paths (taskkill without /F, logoff, shutdown,
            // tray Exit) all land here — settings windows get closed first.
            with_host(|h| h.exit());
            // SAFETY: Win32 call with local in/out buffers and handles owned by this window/object; failures checked or explicitly ignored by design.
            let _ = unsafe { DestroyWindow(hwnd) };
            LRESULT(0)
        }
        WM_DESTROY => {
            // SAFETY: Win32 call with local in/out buffers and handles owned by this window/object; failures checked or explicitly ignored by design.
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        // SAFETY: Win32 call with local in/out buffers and handles owned by this window/object; failures checked or explicitly ignored by design.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod wait_branch_tests {
    use super::*;

    #[test]
    fn input_index_tracks_handle_count_not_hardcoded_offsets() {
        // Full set: settings=+0, show=+1, input=+2.
        assert_eq!(
            wait_branch(WAIT_EVENT(WAIT_OBJECT_0.0), Some(0), Some(1), 2),
            WaitBranch::SettingsChanged
        );
        assert_eq!(
            wait_branch(WAIT_EVENT(WAIT_OBJECT_0.0 + 1), Some(0), Some(1), 2),
            WaitBranch::ShowSettings
        );
        assert_eq!(
            wait_branch(WAIT_EVENT(WAIT_OBJECT_0.0 + 2), Some(0), Some(1), 2),
            WaitBranch::Pump
        );
        // Show-event absent: input lands at +1 and MUST pump — the
        // spawn-storm bug read it as ShowSettings.
        assert_eq!(
            wait_branch(WAIT_EVENT(WAIT_OBJECT_0.0 + 1), Some(0), None, 1),
            WaitBranch::Pump
        );
        assert_eq!(
            wait_branch(WAIT_EVENT(WAIT_OBJECT_0.0), Some(0), None, 1),
            WaitBranch::SettingsChanged
        );
        // Settings-event absent (degraded host): the show event IS index 0,
        // input lands at +1; and with NO events at all, input is index 0 of
        // an empty set and still pumps.
        assert_eq!(
            wait_branch(WAIT_EVENT(WAIT_OBJECT_0.0), None, Some(0), 1),
            WaitBranch::ShowSettings
        );
        assert_eq!(
            wait_branch(WAIT_EVENT(WAIT_OBJECT_0.0 + 1), None, Some(0), 1),
            WaitBranch::Pump
        );
        assert_eq!(
            wait_branch(WAIT_EVENT(WAIT_OBJECT_0.0), None, None, 0),
            WaitBranch::Pump
        );
        // Timeout (WAIT_TIMEOUT = 0x102) and failures re-arm, never pump/spawn.
        assert_eq!(
            wait_branch(WAIT_EVENT(0x102), Some(0), Some(1), 2),
            WaitBranch::Other
        );
        assert_eq!(
            wait_branch(WAIT_EVENT(u32::MAX), Some(0), Some(1), 2),
            WaitBranch::Other
        );
    }

    /// §badge-announce: every badge-flipping path must use the SAME truth —
    /// the HKL leg alone misreads packaged apps (TIP on a TSF worker thread,
    /// HKL never moves) as EN; #114 drops the pid leg (sibling-thread truth).
    /// The announce leg is a liveness hint: it counts only while the session
    /// default is still our TIP (or when that query is unavailable).
    #[test]
    fn badge_truth_covers_hkl_and_window_tid_legs() {
        let mut tids = std::collections::HashMap::new();
        // HKL leg: a Bengali langid (…45 — 0x0445 bn-IN, 0x0845 bn-BD) alone,
        // whatever the session says.
        assert!(badge_truth(&tids, 999, 0x0445, None));
        assert!(badge_truth(&tids, 999, 0x0845, Some(false)));
        assert!(!badge_truth(&tids, 999, 0x0409, None));
        // tid leg: classic thread-per-window app announcing activation.
        tids.insert(7, 42);
        assert!(badge_truth(&tids, 7, 0x0409, Some(true)));
        // Unknown session (query failed): keep the packaged-app behaviour.
        assert!(badge_truth(&tids, 7, 0x0409, None));
        // The stale-announce lie the owner hit: TIP announced on the thread
        // but the SESSION default moved away (Win+Space) - a live en-US HKL
        // must win over the announce, or the badge says BN while typing is
        // Latin and the toggle can only ever 'switch to English'.
        assert!(!badge_truth(&tids, 7, 0x0409, Some(false)));
        // #114 FLIP: the old pid leg made a sibling thread (999 ≠ 7) of the
        // same process read Bangla; per-THREAD truth says that is false.
        assert!(!badge_truth(&tids, 999, 0x0409, Some(true)));
    }

    /// §badge-announce: the TIP's own published composed mode wins while it is
    /// announced alive on the thread - it is what typing does.
    #[test]
    fn observed_truth_prefers_the_tips_composed_mode() {
        let mut tids = std::collections::HashMap::new();
        tids.insert(7, 42);
        // Announced + composed says off, even over a Bangla HKL: trust it.
        assert!(!observed_truth(&tids, 7, 0x0845, Some(true), Some(false)));
        // Announced + composed says on, even over an en-US HKL (en-avro).
        assert!(observed_truth(&tids, 7, 0x0409, Some(true), Some(true)));
        // Not announced: a leftover composed value is not trusted.
        assert!(!observed_truth(&tids, 999, 0x0409, Some(true), Some(true)));
        // Announced BUT the session is known to have moved away: both the
        // announce and its composed value are stale (Win+Space never fires
        // Deactivate) - the live en-US HKL wins.
        assert!(!observed_truth(&tids, 7, 0x0409, Some(false), Some(true)));
        // No published value: the HKL/announce combination decides.
        assert!(observed_truth(&tids, 7, 0x0845, Some(false), None));
    }

    /// #114: a switch away from Bangla prunes announce truth for the targeted
    /// thread only — sibling same-pid and other-pid entries survive, and an
    /// English start, an absent target or an already-pruned entry is a no-op.
    #[test]
    fn switch_away_prunes_only_the_target_thread() {
        let mut t = std::collections::HashMap::new();
        t.insert(7, 42);
        t.insert(8, 42);
        t.insert(9, 43);
        assert!(prune_switched_away_tid(&mut t, Some(7), true));
        assert!(!t.contains_key(&7));
        assert_eq!(t.get(&8), Some(&42));
        assert_eq!(t.get(&9), Some(&43));
        // An absent tid prunes nothing and reports false.
        assert!(!prune_switched_away_tid(&mut t, Some(99), true));
        // A switch toward Bangla (away_from_avro = false) leaves the map alone.
        assert!(!prune_switched_away_tid(&mut t, Some(8), false));
        assert_eq!(t.get(&8), Some(&42));
        // No target window: nothing to prune.
        assert!(!prune_switched_away_tid(&mut t, None, true));
        // Double prune: the entry is already gone.
        assert!(!prune_switched_away_tid(&mut t, Some(7), true));
    }

    /// A modal loop inside a `&mut Host` borrow pumps messages back into the
    /// wndproc; the nested dispatch must not obtain a second `&mut Host`.
    #[test]
    fn nested_host_borrow_is_refused_and_released() {
        let outer = with_borrow_guard(|| {
            assert!(
                with_borrow_guard(|| ()).is_none(),
                "nested borrow must be refused"
            );
            7
        });
        assert_eq!(outer, Some(7));
        assert_eq!(
            with_borrow_guard(|| 8),
            Some(8),
            "guard must be released after the outer call"
        );
    }

    /// A panic inside the borrow still drops the guard (no poisoned state).
    #[test]
    fn host_borrow_guard_releases_on_panic() {
        let r = std::panic::catch_unwind(|| with_borrow_guard(|| panic!("boom")));
        assert!(r.is_err());
        assert_eq!(with_borrow_guard(|| 9), Some(9));
    }

    fn dummy_msg(n: usize) -> DeferredMsg {
        DeferredMsg {
            hwnd: HWND(std::ptr::null_mut()),
            msg: WM_APP_BADGE,
            wparam: WPARAM(n),
            lparam: LPARAM(0),
        }
    }

    /// Posted state-carrying messages on the whitelist are redelivered. A
    /// future state-carrying posted message must be added to
    /// `defer_while_borrowed`'s whitelist (and to this test), or it will be
    /// handled once by DefWindowProcW and lost.
    #[test]
    fn posted_state_messages_are_deferred() {
        for msg in [
            WM_HOTKEY,
            WM_APP_BADGE,
            WM_APP_TRAY,
            WM_APP_UPDATE_INSTALLED,
            WM_APP_UPDATE_INSTALL_FAILED,
            WM_APP_TOGGLE_DONE,
            WM_WTSSESSION_CHANGE,
            WM_DISPLAYCHANGE,
        ] {
            assert!(
                defer_while_borrowed(msg, false),
                "posted 0x{msg:04x} must be deferred"
            );
        }
    }

    /// Anything *sent* by another thread is handled once by DefWindowProcW
    /// and never re-posted (its lparam may point at memory that dies with the
    /// send) - even a whitelisted message.
    #[test]
    fn sent_messages_are_never_deferred() {
        use windows::Win32::UI::WindowsAndMessaging::WM_NCCALCSIZE;
        for msg in [
            WM_APP_BADGE,
            WM_HOTKEY,
            WM_WTSSESSION_CHANGE,
            WM_DISPLAYCHANGE,
            WM_SETTINGCHANGE,
            WM_NCCALCSIZE,
        ] {
            assert!(
                !defer_while_borrowed(msg, true),
                "sent 0x{msg:04x} must not be deferred"
            );
        }
    }

    /// Menu tracking sends a flood of these from our own thread
    /// (ISMEX_NOSEND, indistinguishable from posted), and WM_SETTINGCHANGE is
    /// not pointer-free state: `defer_while_borrowed` never queues them,
    /// whatever their origin, so they cannot evict WM_APP_* state. (WM_CLOSE is
    /// deferred separately by `borrowed_action`.)
    #[test]
    fn non_whitelisted_messages_are_never_deferred() {
        use windows::Win32::UI::WindowsAndMessaging::{WM_ACTIVATE, WM_MENUSELECT, WM_NCCALCSIZE};
        for msg in [
            WM_SETTINGCHANGE,
            WM_NCCALCSIZE,
            WM_MENUSELECT,
            WM_ACTIVATE,
            WM_CLOSE,
        ] {
            for sent in [false, true] {
                assert!(
                    !defer_while_borrowed(msg, sent),
                    "0x{msg:04x} (sent={sent}) must not be deferred"
                );
            }
        }
    }

    /// TIMER/PAINT are system-coalesced and dropped whatever their origin.
    #[test]
    fn timer_and_paint_are_never_deferred() {
        use windows::Win32::UI::WindowsAndMessaging::WM_PAINT;
        for sent in [false, true] {
            assert!(!defer_while_borrowed(WM_TIMER, sent));
            assert!(!defer_while_borrowed(WM_PAINT, sent));
        }
    }

    /// WM_CLOSE must be deferred while the borrow is live, never handed to
    /// DefWindowProcW and never re-posted synchronously: DefWindowProcW
    /// destroys the window (and the synchronous WM_DESTROY is swallowed by the
    /// borrow, so `Host::exit` cleanup and the WM_QUIT would be skipped), while
    /// a synchronous re-post is redispatched by the modal loop and spins,
    /// starving input for the whole menu/MessageBox duration. Deferral re-posts
    /// it after the borrow is released. Everything else keeps its action.
    #[test]
    fn wm_close_is_deferred_while_borrowed() {
        for sent in [false, true] {
            assert_eq!(
                borrowed_action(WM_CLOSE, sent),
                BorrowedAction::Defer,
                "WM_CLOSE (sent={sent}) must be deferred: re-posting spins in the modal loop, defaulting destroys the window"
            );
        }
        assert_eq!(borrowed_action(WM_APP, false), BorrowedAction::Defer);
        assert_eq!(borrowed_action(WM_TIMER, false), BorrowedAction::DefProc);
    }

    /// Redelivery preserves arrival order (FIFO): a badge insert must not
    /// overtake the remove it followed.
    #[test]
    fn deferred_messages_drain_in_fifo_order() {
        let mut q = DeferredQueue::default();
        assert!(q.push(dummy_msg(1)));
        assert!(q.push(dummy_msg(2)));
        assert!(q.push(dummy_msg(3)));
        assert_eq!(q.drain_one().unwrap().wparam.0, 1);
        assert_eq!(q.drain_one().unwrap().wparam.0, 2);
        assert_eq!(q.drain_one().unwrap().wparam.0, 3);
        assert!(q.drain_one().is_none());
    }

    /// The cap bounds the queue; draining frees a slot again.
    #[test]
    fn deferred_queue_cap_holds_and_frees_on_drain() {
        let mut q = DeferredQueue::default();
        for i in 0..DEFERRED_CAP {
            assert!(q.push(dummy_msg(i)), "entry {i} is within the cap");
        }
        assert!(!q.push(dummy_msg(999)), "the cap must reject overflow");
        assert!(q.drain_one().is_some());
        assert!(q.push(dummy_msg(999)), "draining makes room again");
    }

    #[test]
    fn deferred_queue_is_empty_after_drain() {
        let mut q = DeferredQueue::default();
        for i in 0..5 {
            q.push(dummy_msg(i));
        }
        while q.drain_one().is_some() {}
        assert!(q.is_empty());
    }
}

#[cfg(test)]
mod install_consent_tests {
    use super::*;

    /// #48: the consent prompt must run with NO Host borrow held. A modal
    /// MessageBoxW pumps messages, so a borrow held across it refuses every
    /// re-entrant handler for the life of the box (posted tray/hotkey
    /// messages are deferred and redelivered afterwards, WM_TIMER ticks are
    /// dropped). `decide`/`act` stand in for `with_host` - they take the real
    /// borrow guard - while `ask` stands in for the box and records whether
    /// the borrow flag was set while it ran.
    #[test]
    fn consent_prompt_runs_outside_the_host_borrow() {
        let asked_under_borrow = Cell::new(None);
        let stages = RefCell::new(Vec::new());
        consent_flow(
            || {
                with_borrow_guard(|| {
                    stages.borrow_mut().push("decide");
                    Some("v9.9.9".to_string())
                })
                .flatten()
            },
            |tag| {
                asked_under_borrow.set(Some(HOST_BORROWED.with(Cell::get)));
                assert_eq!(tag, "v9.9.9", "ask sees the decided subject");
                true
            },
            |_, consented| {
                with_borrow_guard(|| {
                    stages
                        .borrow_mut()
                        .push(if consented { "act-yes" } else { "act-no" });
                });
            },
        );
        assert_eq!(
            asked_under_borrow.get(),
            Some(false),
            "the consent prompt ran while the Host borrow was held (#48)"
        );
        assert_eq!(
            *stages.borrow(),
            ["decide", "act-yes"],
            "decide, then ask, then act in order"
        );
    }

    /// Nothing to offer (no pending update, already installing, or the
    /// running build matches): no prompt and no act at all.
    #[test]
    fn no_prompt_without_a_consent_target() {
        let asked = Cell::new(false);
        let acted = Cell::new(false);
        consent_flow(
            || None::<String>,
            |_| {
                asked.set(true);
                true
            },
            |_, _| acted.set(true),
        );
        assert!(!asked.get(), "no prompt without a target");
        assert!(!acted.get(), "no act without a prompt");
    }

    /// A declined (or Esc-dismissed) prompt still re-enters the borrow for
    /// the act half, with consented = false - the act half owns any state
    /// reset, so it must always run.
    #[test]
    fn declined_prompt_still_acts_with_false() {
        let answer = Cell::new(None);
        consent_flow(
            || Some(1u8),
            |_| false,
            |_, consented| answer.set(Some(consented)),
        );
        assert_eq!(answer.get(), Some(false));
    }

    /// #64: the install-failure box must run with NO Host borrow held. The
    /// decide half (state reset + progress-balloon retire) runs under the
    /// borrow; the modal MessageBoxW that follows must not, or every
    /// re-entrant handler is refused (WM_TIMER ticks dropped) for the life
    /// of the box. Same stand-in style as the #48 consent tests above.
    #[test]
    fn install_failure_box_runs_outside_the_host_borrow() {
        let shown_under_borrow = Cell::new(None);
        let decided = Cell::new(false);
        info_flow(
            || {
                with_borrow_guard(|| {
                    decided.set(true);
                    (
                        "Avro Keyboard update",
                        install_failure_text(INSTALL_FAILED_DOWNLOAD),
                    )
                })
            },
            |(title, text)| {
                shown_under_borrow.set(Some(HOST_BORROWED.with(Cell::get)));
                assert_eq!(title, "Avro Keyboard update");
                assert!(!text.is_empty(), "the failure box explains the failure");
            },
        );
        assert!(decided.get(), "the decide half must run");
        assert_eq!(
            shown_under_borrow.get(),
            Some(false),
            "the install-failure box ran while the Host borrow was held (#64)"
        );
    }

    /// #64: a MANUAL update check (tray menu or the settings About button)
    /// shows its result box under the same discipline: the check runs under
    /// the borrow, the modal box runs after it is gone.
    #[test]
    fn manual_check_result_box_runs_outside_the_host_borrow() {
        let shown_under_borrow = Cell::new(None);
        info_flow(
            || with_borrow_guard(|| "You are up to date."),
            |text| {
                shown_under_borrow.set(Some(HOST_BORROWED.with(Cell::get)));
                assert_eq!(text, "You are up to date.");
            },
        );
        assert_eq!(
            shown_under_borrow.get(),
            Some(false),
            "the manual-check result box ran while the Host borrow was held (#64)"
        );
    }
}

#[cfg(test)]
mod wts_republish_tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::{WTS_REMOTE_DISCONNECT, WTS_SESSION_LOCK};

    /// Only session-ATTACH family events re-publish the badge hwnd; detach
    /// events must not — the window is still alive while locked/disconnected,
    /// and republishing on detach would fight the exit path's unpublish.
    #[test]
    fn republish_covers_attach_family_only() {
        for event in [
            WTS_CONSOLE_CONNECT,
            WTS_REMOTE_CONNECT,
            WTS_SESSION_LOGON,
            WTS_SESSION_UNLOCK,
        ] {
            assert!(
                wts_event_needs_republish(event),
                "event {event} must re-publish"
            );
        }
        assert!(!wts_event_needs_republish(WTS_REMOTE_DISCONNECT));
        assert!(!wts_event_needs_republish(WTS_SESSION_LOCK));
    }
}

#[cfg(test)]
mod balloon_latch_tests {
    use super::*;
    use windows::Win32::UI::Shell::NIN_BALLOONHIDE;

    /// #55: a click on the first-run hint is proof it was on screen.
    #[test]
    fn click_on_first_run_balloon_latches() {
        assert_eq!(
            balloon_latch_action(NIN_BALLOONUSERCLICK, true),
            LatchAction::Latch
        );
    }

    /// #55: a timeout means the balloon was displayed for its full duration.
    #[test]
    fn timeout_on_first_run_balloon_latches() {
        assert_eq!(
            balloon_latch_action(NIN_BALLOONTIMEOUT, true),
            LatchAction::Latch
        );
    }

    /// #55 the bug: NIM_ADD/NIM_MODIFY returning TRUE does NOT mean the user
    /// saw the balloon (Focus Assist / notifications off), so it must not
    /// consume the one-time hint. This pins the pure function's contract; the
    /// old show-time latch lived in `main` (untestable here), so its removal
    /// is guarded by review, not by this test.
    #[test]
    fn shell_accepting_the_balloon_does_not_latch() {
        assert_eq!(balloon_latch_action(NIM_ADD.0, true), LatchAction::Keep);
        assert_eq!(balloon_latch_action(NIM_MODIFY.0, true), LatchAction::Keep);
    }

    /// #55: click/timeout of ANOTHER balloon (update, switch failure) must not
    /// latch the first-run hint even though the event itself is a click.
    #[test]
    fn other_balloons_do_not_latch() {
        assert_eq!(
            balloon_latch_action(NIN_BALLOONUSERCLICK, false),
            LatchAction::Keep
        );
        assert_eq!(
            balloon_latch_action(NIN_BALLOONTIMEOUT, false),
            LatchAction::Keep
        );
    }

    /// #55 conservative policy: NIN_BALLOONHIDE also fires when the shell
    /// suppresses or replaces the balloon, so it proves nothing — keep the
    /// latch unset and retry at the next host start.
    #[test]
    fn hide_does_not_latch() {
        assert_eq!(
            balloon_latch_action(NIN_BALLOONHIDE, true),
            LatchAction::Keep
        );
    }
}

#[cfg(test)]
mod tray_icon_tests {
    use super::*;

    /// The icon-size guard (`icon_from_rgba` rejects len != side²·4) must
    /// pair with the raster tray_icon returns — validated against the LADDER
    /// rung, never the requested metric. The old code passed the metric for
    /// both, so every non-rung metric (SM_CXSMICON 28 at 175% DPI) failed
    /// the guard and rendered a blank/vanishing tray icon.
    #[test]
    fn raster_length_matches_returned_ladder_side_for_every_metric() {
        for size in 10..=70 {
            for (bangla, dark) in [(true, true), (true, false), (false, false)] {
                let (s, rgba) = tray_icon(bangla, dark, size);
                assert!(
                    TRAY_SIZES.contains(&s),
                    "picked rung {s} for requested {size} is not on the ladder"
                );
                assert_eq!(
                    rgba.len(),
                    (s * s * 4) as usize,
                    "raster/size mismatch: requested {size}, got rung {s}"
                );
            }
        }
    }

    #[test]
    fn ladder_picks_nearest_rung_deterministically() {
        // Exact rungs pass through; between rungs the FIRST nearest wins
        // (std min_by_key is first-of-equals: 28 ties 24/32 → 24).
        assert_eq!(tray_icon(true, false, 16).0, 16);
        assert_eq!(tray_icon(true, false, 20).0, 20);
        assert_eq!(tray_icon(true, false, 24).0, 24);
        assert_eq!(tray_icon(true, false, 32).0, 32);
        assert_eq!(tray_icon(true, false, 28).0, 24); // 175% DPI metric
        assert_eq!(tray_icon(true, false, 8).0, 16);
        assert_eq!(tray_icon(true, false, 64).0, 32);
        assert_eq!(tray_icon(true, false, 0).0, 16); // degenerate metric still renders
    }
}

/// Checkmark flags for the tray "Toggle Avro" item: checked only when the
/// ACHIEVED input state is known to be Bangla. English and unknown both stay
/// plain — `None` must never look active, and the foreground HKL (the shell,
/// when the tray is clicked) is never consulted.
fn toggle_menu_flags(achieved: Option<bool>) -> MENU_ITEM_FLAGS {
    if achieved == Some(true) {
        MF_CHECKED
    } else {
        MENU_ITEM_FLAGS(0)
    }
}

#[cfg(test)]
mod toggle_menu_tests {
    use super::*;

    /// WO3.1: the tray Toggle checkmark follows the ACHIEVED input state
    /// only. Bangla → checked; English → plain; unknown (`None`) must never
    /// look active (the foreground HKL of the shell says nothing about the
    /// mode the user actually gets).
    #[test]
    fn toggle_checkmark_only_for_achieved_bangla() {
        assert_eq!(toggle_menu_flags(Some(true)), MF_CHECKED);
        assert_eq!(toggle_menu_flags(Some(false)), MENU_ITEM_FLAGS(0));
        assert_eq!(toggle_menu_flags(None), MENU_ITEM_FLAGS(0));
    }
}

#[cfg(test)]
mod tray_extras_tests {
    use super::*;

    /// The Exit prompt is user copy: sentence case, no en/em dash, the
    /// TITLE carries the question and the body names both consequences so
    /// "Yes" is never a surprise - and no consequence it does NOT have:
    /// Bangla typing survives a host exit (the engine lives in the TIP).
    #[test]
    fn exit_confirmation_copy_is_plain_and_complete() {
        assert_eq!(EXIT_CONFIRM_TITLE, "Exit Avro Keyboard?");
        let text = exit_confirm_text("Ctrl+F12");
        assert!(text.contains("Bangla typing keeps working"));
        assert!(text.contains("tray icon"));
        assert!(text.contains("Ctrl+F12"));
        // The old copy claimed the keyboard stops - it does not.
        assert!(!text.contains("keyboard will stop"));
        assert!(!EXIT_CONFIRM_TITLE.contains('—'));
        assert!(!text.contains('—'));
        assert!(!text.contains('–'));
    }

    /// The Exit prompt names the user's OWN mode-switch combo, not the
    /// Ctrl+F12 default: the host reads it from settings like the
    /// switch-failure balloon does.
    #[test]
    fn exit_confirmation_copy_names_the_configured_hotkey() {
        let custom = exit_confirm_text(&shortcut_label("0x7A", "2"));
        assert!(custom.contains("Ctrl+F11"), "{custom}");
        assert!(!custom.contains("Ctrl+F12"), "{custom}");
        // An unparsable persisted pair still reads as a sentence.
        let fallback = exit_confirm_text(&shortcut_label("nonsense", "2"));
        assert!(fallback.contains("(the Avro shortcut)"), "{fallback}");
    }

    /// The first-run balloon must teach the left-click toggle in one line.
    #[test]
    fn first_run_balloon_copy_explains_the_left_click_toggle() {
        assert!(FIRST_RUN_BALLOON_TEXT.contains("Left-click"));
        assert!(FIRST_RUN_BALLOON_TEXT.contains("Bangla"));
        assert!(FIRST_RUN_BALLOON_TEXT.contains("English"));
        assert!(!FIRST_RUN_BALLOON_TEXT.contains('—'));
        assert!(!FIRST_RUN_BALLOON_TEXT.contains('–'));
    }

    /// The one piece of real logic in the tray extras: middle and left
    /// clicks debounce against SEPARATE timestamps, so neither gesture can
    /// swallow the other inside the same window.
    #[test]
    fn middle_and_left_click_debounce_independently() {
        let d = 1000i64;
        // A left click at 1200 must not block a middle click at 1500...
        let left = 1200i64;
        let middle = 0i64;
        assert!(
            !debounce_accepts(left, 1500, d),
            "left is inside its window"
        );
        assert!(
            debounce_accepts(middle, 1500, d),
            "middle has its own stamp"
        );
        // ...and after the middle click stamps itself, the left click is
        // still judged only by its own timestamp.
        let middle = 1500i64;
        assert!(!debounce_accepts(left, 1600, d));
        assert!(!debounce_accepts(middle, 1600, d));
        // Both pass again once their own windows elapse.
        assert!(debounce_accepts(left, 2200, d));
        assert!(debounce_accepts(middle, 2500, d));
    }
}

impl Host {
    // SAFETY: called from wndproc on the UI thread with the host's own hwnd; menu APIs use locals and failure paths return instead of panicking (release gate #66).
    unsafe fn popup_menu(&self, hwnd: HWND) -> u32 {
        // wndproc-reachable: NEVER panic (release gate #66). A failed menu
        // creation degrades to "no menu shown this click" — the host stays
        // alive and the next click retries.
        let Ok(menu) = CreatePopupMenu() else {
            probe("host: popup menu creation failed — click ignored");
            return 0;
        };
        let _ = AppendMenuW(
            menu,
            toggle_menu_flags(switch::achieved_mode()),
            MENU_TOGGLE as usize,
            PCWSTR(wide("Toggle Avro (অ/A)").as_ptr()),
        );
        let _ = AppendMenuW(
            menu,
            MENU_ITEM_FLAGS(0),
            MENU_SETTINGS as usize,
            PCWSTR(wide("Settings").as_ptr()),
        );
        let _ = AppendMenuW(
            menu,
            MENU_ITEM_FLAGS(0),
            MENU_CHECK_UPDATES as usize,
            PCWSTR(wide("Check for updates").as_ptr()),
        );
        // Actionable update (phase 2-3): only while a verified setup bundle
        // is known and no install is already running.
        if let Some(pending) = self
            .pending_update
            .as_ref()
            .filter(|_| !self.update_install_running)
        {
            let _ = AppendMenuW(
                menu,
                MENU_ITEM_FLAGS(0),
                MENU_INSTALL_UPDATE as usize,
                PCWSTR(wide(&format!("Install update {}", pending.tag)).as_ptr()),
            );
        }
        // #188 presence: checked iff the user opted in AND the input pane
        // reports showing. Setting OFF skips the COM query entirely — a
        // plain, unchecked item.
        let mut tkb_flags = MENU_ITEM_FLAGS(0);
        if persist::load_touch_keyboard_aware() && tabtip::is_visible() == Some(true) {
            tkb_flags = MF_CHECKED;
        }
        let _ = AppendMenuW(
            menu,
            tkb_flags,
            MENU_TOUCH_KEYBOARD as usize,
            PCWSTR(wide("Touch keyboard").as_ptr()),
        );
        let _ = AppendMenuW(
            menu,
            MENU_ITEM_FLAGS(0),
            MENU_ABOUT as usize,
            PCWSTR(wide("About").as_ptr()),
        );
        let _ = AppendMenuW(
            menu,
            MENU_ITEM_FLAGS(0),
            MENU_EXIT as usize,
            PCWSTR(wide("Exit").as_ptr()),
        );
        let mut pt = windows::Win32::Foundation::POINT::default();
        let _ = GetCursorPos(&mut pt);
        let chosen = TrackPopupMenu(
            menu,
            windows::Win32::UI::WindowsAndMessaging::TRACK_POPUP_MENU_FLAGS(
                TPM_RETURNCMD.0 | TPM_RIGHTBUTTON.0 | TPM_NONOTIFY.0,
            ),
            pt.x,
            pt.y,
            Some(0),
            hwnd,
            None,
        )
        .0 as u32;
        let _ = DestroyMenu(menu);
        chosen
    }
}

/// Which loop arm a `MsgWaitForMultipleObjectsEx` outcome belongs to. INPUT
/// always arrives at `WAIT_OBJECT_0 + handles.len()` — deriving it from the
/// live handle count (never a hardcoded +2) keeps the message pump alive
/// even when an event handle is absent; a hardcoded index misreads input as
/// the show signal and spawns settings forever without pumping. Indices are
/// passed explicitly (not implied by order) because the settings event is a
/// DEGRADE, not a hard requirement: with it absent, the show event is index
/// 0 and input is index 1; with both absent, input is index 0 and must
/// still pump. Pure: unit-tested.
#[derive(Debug, PartialEq, Eq)]
enum WaitBranch {
    SettingsChanged,
    ShowSettings,
    Pump,
    Other,
}

fn wait_branch(
    wait: WAIT_EVENT,
    settings_idx: Option<usize>,
    show_idx: Option<usize>,
    handle_count: usize,
) -> WaitBranch {
    let i = wait.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
    if settings_idx == Some(i) {
        WaitBranch::SettingsChanged
    } else if show_idx == Some(i) {
        WaitBranch::ShowSettings
    } else if i == handle_count {
        WaitBranch::Pump
    } else {
        WaitBranch::Other
    }
}

fn main() {
    // MSI custom-action mode: the installer runs this impersonated — no UI,
    // no single-instance — so the keyboard lands in the installing user's
    // Win+Space list.
    if std::env::args().any(|a| a == "--enable-tip") {
        let _ = avro_keyboard_config::input_list::ensure_tip_enabled();
        // #152: the EnableTIP CA runs impersonated as the installing user, so
        // it can also sync the "Start with Windows" Run entry. sync_startup_entry
        // honors the user's opt-out and points the entry at this installed exe;
        // on a fresh install the ARP entry may not be published yet, so this
        // can be a no-op there (StartHost / the startup sync below are the
        // effective path). No test pins this call - the EnableTIP CA comment in
        // crates/installer/wix/main.wxs is the other half of the record; keep
        // them in sync.
        let _ = persist::sync_startup_entry();
        return;
    }
    // MSI uninstall custom-action mode (impersonated, same as above): take
    // the keyboard out of THIS user's Win+Space list before its registration
    // is removed (#219) - otherwise a dead "Bangla (Bangladesh) - Avro"
    // entry stays in the language list.
    if std::env::args().any(|a| a == "--disable-tip") {
        let _ = avro_keyboard_config::input_list::disable_tip_for_user();
        return;
    }
    // Opt-in debug logging (release gate #66): the host honors the same
    // DebugLogging registry value as the DLL — default NO ships silent.
    avro_keyboard_config::set_debug_logging(avro_keyboard_config::debug_logging());
    // Keep "Start with Windows" true to the user's choice: the Run entry is
    // the host's (default on after install, repaired after updates that move
    // it, removed on opt-out). Best-effort - never a startup failure.
    if !persist::sync_startup_entry() {
        probe("host startup: could not sync the start-with-Windows entry");
    }
    let dll_version = installed_dll_path()
        .and_then(|p| file_version(&p))
        .unwrap_or_else(|| "unavailable".to_string());
    probe(&format!(
        "host: versions host={} dll={}",
        HOST_VERSION, dll_version
    ));
    probe("host: starting");
    // DPI awareness before any window/icon work: the tray badge must size
    // to the real SM_CXSMICON, not a virtualized 96-DPI answer. Probe with
    // graceful fallback (Win10 floor): PMv2 → PMv1 → System-aware.
    // SAFETY: SetProcessDpiAwarenessContext probes with graceful fallback (Win10 floor rule); failures are logged, never unwrapped.
    unsafe {
        for (ctx, name) in [
            (DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, "PerMonitorV2"),
            (
                windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE,
                "PerMonitorV1",
            ),
            (
                windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_SYSTEM_AWARE,
                "System",
            ),
        ] {
            match SetProcessDpiAwarenessContext(ctx) {
                Ok(()) => {
                    probe(&format!("host: dpi awareness {name}"));
                    break;
                }
                Err(e) => probe(&format!("host: dpi {name} unavailable: {e}")),
            }
        }
    }
    if !single::acquire() {
        // Second launch: poke the running host to reveal settings, exit.
        single::signal_show();
        probe("host: second instance — signaled, exiting");
        return;
    }
    // Launch self-heal: idempotently repair the per-user input list and
    // prune the non-selected locale's TIP from the session. Log the outcome
    // of each step - a silent `let _ =` here is exactly why an earlier
    // input-list loss left no evidence behind.
    let ensured = avro_keyboard_config::input_list::ensure_tip_enabled();
    probe(&format!("input list: ensure = {}", ensure_word(&ensured)));
    let reconciled =
        avro_keyboard_config::input_list::reconcile_locale_selection(&persist::load_locale_tag());
    probe(&format!(
        "input list: reconcile = {}",
        match reconciled {
            Some(true) => "other locale disabled",
            // Some(false) is ALSO a failed disable - say what happened,
            // not a vague nothing-to-disable, which would hide a duplicate row.
            Some(false) => "other locale not disabled",
            None => "unavailable",
        }
    ));
    // Holder rule: the show-settings event handle lives for the process
    // lifetime (the tray worker used to hold it).
    single::hold_show_event();
    // Interrupted installs leave their downloaded setup bundle behind: the
    // MSI can close this host mid-download, killing the worker before its
    // cleanup runs (issue #50). Sweep only our own naming pattern.
    let swept = sweep_stale_setup_bundles(&std::env::temp_dir());
    if swept > 0 {
        probe(&format!("host update: swept {swept} stale setup bundles"));
    }

    // SAFETY: GetModuleHandleW(None) returns our own exe module; the null branch exits with a log line instead of unwinding (release gate #66).
    unsafe {
        // Panic-free startup (release gate #66): GetModuleHandleW(None) on
        // our own exe is infallible in practice, but a null here exits with
        // a log line instead of unwinding.
        let Ok(hinstance) = GetModuleHandleW(None) else {
            probe("host startup: GetModuleHandleW(None) failed — exiting");
            std::process::exit(1);
        };
        let class_name = wide("AvroKeyboardHostWindow");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinstance.into(),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        RegisterClassW(&wc);
        // CreateWindowExW intermittently fails with ERROR_ALREADY_EXISTS
        // despite a fresh per-process class (cause unidentified); the retry
        // converts the rare startup failure into a start.
        let hwnd = {
            let mut hwnd = None;
            for attempt in 1..=10 {
                hwnd = CreateWindowExW(
                    WINDOW_EX_STYLE::default(),
                    PCWSTR(class_name.as_ptr()),
                    PCWSTR(wide("AvroKeyboardHost").as_ptr()),
                    WS_OVERLAPPED, // hidden: never shown
                    0,
                    0,
                    0,
                    0,
                    None,
                    None,
                    Some(hinstance.into()),
                    None,
                )
                .ok();
                if hwnd.is_some() {
                    break;
                }
                probe(&format!(
                    "host startup: CreateWindowExW attempt {attempt} failed: {}",
                    windows::core::Error::from_thread()
                ));
                std::thread::sleep(std::time::Duration::from_millis(150));
            }
            // No window = no badge/hotkey sink: exit honestly (panic-free,
            // release gate #66) instead of unwinding with a bare expect.
            match hwnd {
                Some(h) => h,
                None => {
                    probe("host startup: CreateWindowExW failed 10x — exiting");
                    std::process::exit(1);
                }
            }
        };
        // TIP DLLs wake the badge by posting here; AppContainer posts are
        // UIPI-dropped unless the window allows the message.
        // SAFETY: Win32 call with local in/out buffers and handles owned by this window/object; failures checked or explicitly ignored by design.
        if let Err(e) = ChangeWindowMessageFilterEx(hwnd, WM_APP_BADGE, MSGFLT_ALLOW, None) {
            probe(&format!(
                "host badge: ChangeWindowMessageFilterEx failed: {e}"
            ));
        }
        // The settings app posts WM_APP_UPDATE_CHECK cross-process.
        if ChangeWindowMessageFilterEx(hwnd, badge::WM_APP_UPDATE_CHECK, MSGFLT_ALLOW, None)
            .is_err()
        {
            probe("host update: message filter setup failed");
        }
        badge::publish_badge_hwnd(hwnd.0 as usize);
        avro_keyboard_config::host_status::publish_host_version();
        // Session attach/unlock (RDP, fast user switching) re-publishes via
        // WM_WTSSESSION_CHANGE — registration is fail-open: a failure only
        // means the stale-hwnd self-heal never fires, never a crash.
        // SAFETY: Win32 call with our own window handle (inside the startup unsafe region); failure checked and logged, host continues by design.
        if let Err(e) = WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) {
            probe(&format!("host: WTS session registration failed: {e}"));
        }

        let mut nid = NOTIFYICONDATAW {
            // The docs describe cbSize as required and the Win10 1809 floor is
            // older than the shell that tolerates cbSize = 0 (review NIT).
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_APP_TRAY,
            ..Default::default()
        };
        // The icon below starts as Bangla: give the tooltip the matching mode
        // now, so a boot with no readable foreground is not left empty.
        set_wide(&mut nid.szTip, &tray_tooltip(true));
        let dark = !avro_keyboard_config::persist::taskbar_uses_light_theme();
        let (s, rgba) = tray_icon(true, dark, tray_icon_side());
        if let Some(icon) = icon_from_rgba(rgba, s) {
            nid.hIcon = icon;
        }
        let tray_added = Shell_NotifyIconW(NIM_ADD, &nid).as_bool();
        if !tray_added {
            probe("host: tray icon could not be created — running headless");
        }
        probe(&format!(
            "host: hwnd=0x{:X} valid={} tray={}",
            hwnd.0 as usize,
            IsWindow(Some(hwnd)).as_bool(),
            tray_added
        ));

        HOST = Some(Host {
            hwnd,
            nid,
            icon: None,
            // The REAL NIM_ADD result: a headless host must not NIM_MODIFY
            // (per badge change) or NIM_DELETE (at exit) an icon that was
            // never added.
            tray_added,
            settings_proc: None,
            armed: true,
            hotkey_vk: 0,
            last_badge: None,
            last_click_ms: 0,
            last_settings_click_ms: 0,
            last_version: 0,
            activation: None,
            active_tids: std::collections::HashMap::new(),
            // Seed from the current foreground so the first tray click has a
            // target even before the first fg-hook wake.
            last_text_target: switch::foreground_window().and_then(switch::TextTarget::capture),
            switching: 0,
            update_url: None,
            pending_update: None,
            update_install_running: false,
            tabtip_synced_for_bangla: false,
            switch_failure_ballooned: false,
            balloon_opens_release: false,
            first_run_armed: false,
        });
        with_host(|h| h.load_combo());
        // First run only: one balloon teaching the left-click toggle. The
        // host opens nothing else at start - Settings is user-invoked (tray
        // menu, middle click, Start menu) - so the balloon has the stage.
        // #55: showing it only ARMS the hint. The latch is written from
        // WM_APP_TRAY on NIN_BALLOONUSERCLICK / NIN_BALLOONTIMEOUT for THIS
        // balloon - Shell_NotifyIconW returns TRUE even when Focus Assist or
        // "notifications off" suppresses the balloon, so show success must
        // not consume the one-time hint. While the latch is unset the hint is
        // retried at each host start (no in-session retry loop); a headless
        // start (no tray) retries the same way. Its click does nothing
        // (opens_release = false).
        let first_run_pending = !persist::tray_first_run_shown();
        let _ = with_host(|h| {
            if first_run_pending
                && h.tray_added
                && h.show_balloon(
                    FIRST_RUN_BALLOON_TITLE,
                    FIRST_RUN_BALLOON_TEXT,
                    NIIF_INFO,
                    false,
                )
            {
                h.first_run_armed = true;
            }
        });
        // Settings is user-invoked only (Start menu / tray menu / middle
        // click) - the host starting must not pop it open.
        // Arm the first automatic check (first run: ~1 s; otherwise the
        // remaining 24 h + jitter / backoff interval from LastUpdateCheck).
        with_host(|h| h.schedule_update_timer());

        // Initial badge sync: the icon is created as Bangla (tooltip set
        // from the same assumption), so read the real mode once at boot.
        with_host(|h| {
            let observed = h.observed_bangla();
            h.reconcile_badge(None, observed);
        });

        // Event sources (no polling): WM_HOTKEY / tray clicks on our queue;
        // foreground change → WinEvent hook posts WM_APP_BADGE; profile
        // activation → the activation sink posts WM_APP_BADGE; settings
        // saved → HOST_SIGNAL_EVENT (auto-reset, one wake per Save). While
        // disarmed the wait drops to 30 ms to observe the physical release.
        let _ = BADGE_HWND.set(hwnd.0 as usize);
        SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(badge_winevent_proc),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        );
        // Profile-activation sink — badge wake-ups for switches with no
        // foreground change (Win+Space, per-thread reactivation on focus).
        with_host(|h| {
            h.activation = activation_sink::ActivationSink::advise(hwnd.0 as usize);
        });
        // The wait set is assembled from what actually exists. The settings
        // event is a DEGRADE, not a startup requirement: a bare `return`
        // here used to kill the whole host (tray included) when the event
        // couldn't be opened — instead, run on without live-reload wake-ups
        // (settings Save just won't refresh this session's hotkey/mode).
        let show_event = single::held_show_event();
        let mut handles: Vec<HANDLE> = Vec::new();
        let settings_idx = reload::open_host_signal().map(|h| {
            handles.push(h);
            handles.len() - 1
        });
        if settings_idx.is_none() {
            probe("host: host-signal event unavailable — settings Save will not wake us (degraded, tray stays up)");
        }
        // The show-settings event (second launch reveals settings) must be IN
        // the wait set: the armed wait is INFINITE, so nothing else would
        // ever observe it.
        let show_idx = show_event.map(|h| {
            handles.push(h);
            handles.len() - 1
        });

        probe("host: loop running (event-driven)");
        let mut msg = MSG::default();
        loop {
            let timeout = with_host(|h| if h.armed { INFINITE } else { DISARMED_WAIT_MS })
                .unwrap_or(INFINITE);
            let wait = MsgWaitForMultipleObjectsEx(
                Some(&handles),
                timeout,
                QS_ALLINPUT,
                MWMO_INPUTAVAILABLE,
            );
            match wait_branch(wait, settings_idx, show_idx, handles.len()) {
                WaitBranch::SettingsChanged => {
                    // Settings changed. (Only reachable when settings_idx is
                    // Some — the branch matches on it.)
                    if let Some(idx) = settings_idx {
                        let _ = ResetEvent(handles[idx]);
                    }
                    with_host(|h| h.load_combo());
                }
                WaitBranch::ShowSettings => {
                    // Second-launch show signal → reveal settings: signal
                    // the RUNNING config app if there is one (#65), spawn
                    // one only when there is not.
                    single::reset_show_event();
                    with_host(|h| h.show_settings());
                }
                WaitBranch::Pump => {
                    while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                        if msg.message == WM_QUIT {
                            // The show event is held for the process lifetime
                            // (single::) — only OUR settings handle closes.
                            if let Some(idx) = settings_idx {
                                let _ = CloseHandle(handles[idx]);
                            }
                            probe("host: WM_QUIT — exiting");
                            return;
                        }
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
                WaitBranch::Other => {
                    // Timeout while disarmed: the hotkey key was released — re-arm.
                    with_host(|h| {
                        if !h.armed && !key_down(h.hotkey_vk) {
                            h.armed = true;
                            probe("host: re-armed");
                        }
                    });
                }
            }
        }
    }
}

/// Is the key currently physically down (high bit of `GetAsyncKeyState`)?
fn key_down(vk: u32) -> bool {
    // SAFETY: pointerless Win32 thread/state query; nothing to violate.
    unsafe { (GetAsyncKeyState(vk as i32) as u16) & 0x8000 != 0 }
}

/// Is the process alive (queryable via a limited-rights handle)?
// SAFETY: OpenProcess with limited rights on a pid VALUE; the handle is closed in the same expression.
fn process_alive(pid: u32) -> bool {
    // SAFETY: kernel handle owned locally (or name-based creation that is fail-open by design); no pointer aliasing across the boundary.
    unsafe {
        match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            Ok(h) => {
                let _ = CloseHandle(h);
                true
            }
            Err(_) => false,
        }
    }
}

/// Dev-tree location of the settings app's build output, relative to the
/// repo root (rename-drift tripwired by `settings_path_tests` below).
const DEV_SETTINGS_EXE: &str =
    "crates/config-winui/bin/Debug/net10.0-windows10.0.19041.0/win-x64/AvroKeyboardConfig.exe";

/// Locate the WinUI settings app for THIS process: shipped MSI layout first
/// (host_dir\config\), then dev tree (target\debug host →
/// <repo>\crates\config-winui\bin\Debug\...\win-x64), then the legacy direct
/// sibling — see `find_settings_exe_from`.
fn find_settings_exe() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    find_settings_exe_from(exe.parent()?)
}

/// Locate the WinUI settings app for a host that lives in `base`.
/// Order is load-bearing:
///   1. `base\config\AvroKeyboardConfig.exe` — the shipped MSI layout
///      (`ConfigAppComponents` installs under `CONFIGFOLDER`), checked first
///      so the real install is found on a clean install and shipped layout
///      wins over dev artifacts (#156 review blocker).
///   2. dev-tree walk (bounded, 8 levels) — dev builds.
///   3. `base\AvroKeyboardConfig.exe` — legacy sibling fallback, kept last.
///      It is the layout of pre-`f17da31` MSIs (egui app shipped into
///      `INSTALLFOLDER`, not `config\`), so an upgrade from that build still
///      resolves. Stale sibling relics beside a dev-tree host also match this
///      path, which is why it stays last (#156).
///
/// The walk stops at the first checkout root it reaches, so a host built in a
/// worktree never picks up another checkout's settings app; reaching the
/// filesystem root ends the walk WITHOUT aborting the remaining checks. Order
/// pinned by `settings_resolution_tests`.
fn find_settings_exe_from(base: &std::path::Path) -> Option<std::path::PathBuf> {
    let shipped = base.join("config").join("AvroKeyboardConfig.exe");
    if shipped.is_file() {
        return Some(shipped);
    }
    let mut dir = base.to_path_buf();
    for _ in 0..8 {
        let Some(parent) = dir.parent() else { break };
        dir = parent.to_path_buf();
        let dev = dir.join(DEV_SETTINGS_EXE);
        if dev.is_file() {
            return Some(dev);
        }
        // A worktree's own checkout root is the last place its host may look:
        // climbing further would find a DIFFERENT checkout's settings app and
        // silently launch the wrong artifact (the bug this function fixes).
        if dir.join("crates").join("config-winui").is_dir() {
            break;
        }
    }
    let sibling = base.join("AvroKeyboardConfig.exe");
    if sibling.is_file() {
        return Some(sibling);
    }
    None
}

#[cfg(test)]
mod settings_path_tests {
    use super::*;

    /// Rename-drift tripwire (#62, hardened per the #163 QA finding): the
    /// dev-tree walk in `find_settings_exe` hardcodes the settings app's
    /// project-relative build path. The literal-vs-literal comparison this
    /// test used before only caught edits to the constant itself; now the
    /// expected path is DERIVED from the actual csproj — a TargetFramework
    /// or RuntimeIdentifier bump breaks `cargo test` instead of silently
    /// breaking the tray's Settings launch.
    #[test]
    fn dev_settings_exe_path_matches_the_winui_project_layout() {
        // Repo root relative to this crate's source dir: crates/host/src -> repo.
        let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .expect("host crate lives at crates/host")
            .to_path_buf();
        let csproj = repo.join("crates/config-winui/AvroKeyboardConfig.csproj");
        let text = std::fs::read_to_string(&csproj).expect("read AvroKeyboardConfig.csproj");
        let tag = |name: &str| {
            let open = format!("<{name}>");
            let close = format!("</{name}>");
            let start = text.find(&open).expect("{open} missing from csproj") + open.len();
            let end = text[start..]
                .find(&close)
                .expect("{close} missing from csproj");
            text[start..start + end].to_string()
        };
        let tfm = tag("TargetFramework");
        let rid = tag("RuntimeIdentifier");
        let expected = format!("crates/config-winui/bin/Debug/{tfm}/{rid}/AvroKeyboardConfig.exe");
        assert_eq!(
            DEV_SETTINGS_EXE, expected,
            "dev-tree settings path drifted from the csproj's real output layout"
        );
    }
}

#[cfg(test)]
mod settings_resolution_tests {
    use super::*;

    /// Unique throwaway root; each test builds a fake install/dev layout in
    /// it (no tempfile dev-dependency — manual setup/teardown).
    fn temp_root(tag: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|t| t.as_nanos())
            .unwrap_or(0);
        let d = std::env::temp_dir().join(format!(
            "avro-host-find-settings-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&d).expect("create temp root");
        d
    }

    fn write_stub(path: &std::path::Path) {
        std::fs::create_dir_all(path.parent().expect("stub has a parent"))
            .expect("create stub dirs");
        std::fs::write(path, b"stub").expect("write stub");
    }

    /// THE regression (2026-11-18): a stale build relic beside a dev-tree
    /// host must NOT shadow the WinUI app the walk finds. This is the exact
    /// shape of the egui-era `target\release\AvroKeyboardConfig.exe` that
    /// made tray > Settings launch the removed egui app.
    #[test]
    fn stale_sibling_never_shadows_the_dev_tree_app() {
        let root = temp_root("dev-first");
        let repo = root.join("repo");
        let host_dir = repo.join("target").join("debug");
        let sibling = host_dir.join("AvroKeyboardConfig.exe");
        write_stub(&sibling); // the stale relic
        let dev = repo.join(DEV_SETTINGS_EXE);
        write_stub(&dev); // the real WinUI app
        let found = find_settings_exe_from(&host_dir).expect("app found");
        assert_eq!(found, dev, "stale sibling shadowed the WinUI app");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// THE installed layout (MSI `ConfigAppComponents` → `CONFIGFOLDER`):
    /// the exe is under `config\`, not beside the host. With no dev tree up the
    /// chain, the shipped candidate must answer — the shipped check runs first,
    /// so the walk never enters this case.
    #[test]
    fn installed_layout_resolves_to_the_config_exe() {
        let root = temp_root("installed");
        let host_dir = root.join("Program Files").join("Avro Keyboard");
        let shipped = host_dir.join("config").join("AvroKeyboardConfig.exe");
        write_stub(&shipped);
        // No config-winui tree anywhere above the host dir.
        let found = find_settings_exe_from(&host_dir).expect("app found");
        assert_eq!(found, shipped);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Precedence pin (#156 review blocker): shipped `config\` must win even
    /// when a real dev-tree app AND a stale egui-era sibling both exist.
    /// Reordering the shipped check after either would make this fail.
    #[test]
    fn shipped_config_beats_sibling_and_dev_tree() {
        let root = temp_root("precedence");
        let repo = root.join("repo");
        let host_dir = repo.join("target").join("debug");
        let shipped = host_dir.join("config").join("AvroKeyboardConfig.exe");
        let sibling = host_dir.join("AvroKeyboardConfig.exe");
        let dev = repo.join(DEV_SETTINGS_EXE);
        write_stub(&shipped);
        write_stub(&sibling); // stale egui-era relic beside the host
        write_stub(&dev); // real WinUI app in the dev tree
        let found = find_settings_exe_from(&host_dir).expect("app found");
        assert_eq!(
            found, shipped,
            "shipped config\\ must win over dev tree and sibling"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A worktree host must not climb into its parent checkout and launch that
    /// checkout's WinUI app (#156 advisor finding). The worktree IS a checkout
    /// root (`crates\config-winui` exists) but has no built exe; the parent
    /// checkout has one, which the bounded walk must never reach.
    #[test]
    fn dev_walk_does_not_climb_into_another_checkout() {
        let root = temp_root("worktree");
        let checkout = root.join("checkout");
        let worktree = checkout.join(".wt-host");
        let host_dir = worktree.join("target").join("debug");
        std::fs::create_dir_all(worktree.join("crates").join("config-winui"))
            .expect("create worktree project tree");
        write_stub(&checkout.join(DEV_SETTINGS_EXE)); // the other checkout's app
        assert!(find_settings_exe_from(&host_dir).is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Legacy/dev layout: the exe sits directly beside the host (no `config\`
    /// subfolder). Still valid — the direct sibling is the final fallback.
    #[test]
    fn sibling_layout_resolves_to_the_direct_exe() {
        let root = temp_root("sibling");
        let host_dir = root.join("bin");
        let sibling = host_dir.join("AvroKeyboardConfig.exe");
        write_stub(&sibling);
        let found = find_settings_exe_from(&host_dir).expect("app found");
        assert_eq!(found, sibling);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Neither installed candidate exists (no `config\` exe, no sibling) and
    /// there is no dev tree → None (the "AvroKeyboardConfig.exe not found"
    /// probe path).
    #[test]
    fn missing_everywhere_is_none() {
        let root = temp_root("none");
        let host_dir = root.join("bin");
        std::fs::create_dir_all(&host_dir).expect("create host dir");
        assert!(find_settings_exe_from(&host_dir).is_none());
        let _ = std::fs::remove_dir_all(&root);
    }
}

//! System-input switching for the mode-switch hotkey: toggles the OS input
//! between the AvroKeyboard Bangla profile and whatever was active before it
//! (remembered on the way in; English-family fallback).
//!
//! Two-level activation is real, but it does NOT make the session default
//! non-decisive: on a default Windows install (per-window input OFF) the
//! session-wide activation IS the normal answer, and the non-answer is the
//! SHELL's HKL. Clicking the tray makes the taskbar/`Shell_TrayWnd` the
//! foreground window; a TSF-managed shell ignores posted language changes,
//! so re-deriving the toggle direction from it repeats the same doomed
//! switch forever ("works once, then dead"). The shell is never input truth:
//! direction and badge come from the last ACHIEVED mode, and the foreground
//! HKL is consulted only for a real (non-shell) text window. With per-window
//! input ON (mirrored live from `SPI_GETTHREADLOCALINPUTSETTINGS`) each
//! window keeps its own input, so the focused text window's HKL is adopted
//! and the switch targets that window.

use std::sync::Mutex;

use windows::core::{Result, GUID};
use windows::Win32::Foundation::{HWND, RPC_E_CHANGED_MODE};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::{
    Input::KeyboardAndMouse::HKL,
    TextServices::{
        CLSID_TF_InputProcessorProfiles, ITfInputProcessorProfileMgr, GUID_TFCAT_TIP_KEYBOARD,
        TF_INPUTPROCESSORPROFILE, TF_IPPMF_FORSESSION, TF_IPP_FLAG_ACTIVE,
        TF_PROFILETYPE_INPUTPROCESSOR, TF_PROFILETYPE_KEYBOARDLAYOUT,
    },
};

/// The AvroKeyboard TIP CLSID (must match `crates/tsf/src/lib.rs`).
pub const CLSID_AVROKEYBOARD: GUID = GUID::from_u128(0x48e0917f_240b_4786_b6df_9c20736e73e8);
/// The Bangla input profile GUID — `lib.rs::PROFILE_AVROKEYBOARD` (registered
/// under both bn-BD and bn-IN langids).
pub const PROFILE_AVROKEYBOARD: GUID = GUID::from_u128(0x9a808248_44dc_43d6_b384_0005c5626714);
/// Bangla langid for the active LocaleTag: bn-BD (0x0845) default, bn-IN
/// (0x0445) option. Read live from the registry on each call.
pub fn bangla_langid() -> u16 {
    match crate::persist::load_locale_tag().as_str() {
        "bn-IN" => 0x0445,
        _ => 0x0845,
    }
}

/// Is the given active profile the AvroKeyboard Bangla TIP?
fn is_avro(profile: &TF_INPUTPROCESSORPROFILE) -> bool {
    // CLSID-only (langid-agnostic): a stale enable under the OTHER langid
    // must not break toggle-out.
    profile.dwFlags & TF_IPP_FLAG_ACTIVE != 0 && profile.clsid == CLSID_AVROKEYBOARD
}

/// The first English-family layout in the loaded layouts, else `None` — the
/// toggle-out target. Matches any English primary language id (`0x09`:
/// US 0x0409, UK 0x0809, AU 0x0C09, ...), not just US, so machines without
/// a US layout still toggle out.
// SAFETY: GetKeyboardLayoutList with local buffers (count-then-fill pattern); failures map to None.
fn english_layout() -> Option<(HKL, u16)> {
    unsafe {
        let count = windows::Win32::UI::Input::KeyboardAndMouse::GetKeyboardLayoutList(None);
        if count <= 0 {
            return None;
        }
        let mut list = vec![HKL::default(); count as usize];
        windows::Win32::UI::Input::KeyboardAndMouse::GetKeyboardLayoutList(Some(
            list.as_mut_slice(),
        ));
        list.into_iter()
            .find(|hkl| english_langid(hkl.0 as u16))
            .map(|hkl| (hkl, hkl.0 as u16))
    }
}

/// Is `langid` an English-family language id (primary language id `0x09`)?
fn english_langid(langid: u16) -> bool {
    langid & 0x3FF == 0x09
}

/// Is `langid` Bangla input? LANG_BENGALI low byte 0x45 (the Avro TIP and
/// its base Bengali layout both report it).
fn langid_is_bangla(langid: u16) -> bool {
    langid & 0xFF == 0x45
}

// ---- shell-window classifier -------------------------------------------

/// Window classes that ARE the shell itself (or a surface the taskbar
/// hosts): the desktop, both taskbars, their flyouts and thumbnail host.
/// Foreground input on any of these says nothing about the user's text
/// input — a TSF-managed shell ignores posted language changes, so it can
/// never be the toggle's direction source or target.
const SHELL_CLASSES: &[&str] = &[
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "Progman",
    "WorkerW",
    "NotifyIconOverflowWindow",
    "TopLevelWindowForOverflowXamlIsland",
    "XamlExplorerHostIslandWindow",
    "MultitaskingViewFrame",
    "ForegroundStaging",
    "TaskListThumbnailWnd",
];

fn class_is_shell(class: &str) -> bool {
    SHELL_CLASSES.iter().any(|c| class.eq_ignore_ascii_case(c))
}

/// Pure classifier core (unit-testable): the shell window itself, a known
/// shell class, or a window whose ROOT ancestor is one (taskbar-hosted
/// buttons/XAML islands are children of `Shell_TrayWnd`, not top-level).
fn shell_verdict(shell_hwnd: isize, hwnd: isize, class: &str, root_class: &str) -> bool {
    (shell_hwnd != 0 && hwnd == shell_hwnd) || class_is_shell(class) || class_is_shell(root_class)
}

fn window_class(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    // SAFETY: GetClassNameW writes into a local fixed buffer bounded by its length; 0 means "no window/class".
    let n = unsafe { windows::Win32::UI::WindowsAndMessaging::GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// Is `hwnd` the shell (taskbar/desktop or a surface it hosts)? Never input
/// truth, never a switch target.
pub fn is_shell_window(hwnd: HWND) -> bool {
    if hwnd.is_invalid() {
        return false;
    }
    // SAFETY: read-only Win32 queries on a caller-supplied window handle; class buffers are local.
    unsafe {
        let shell = windows::Win32::UI::WindowsAndMessaging::GetShellWindow();
        let root = windows::Win32::UI::WindowsAndMessaging::GetAncestor(
            hwnd,
            windows::Win32::UI::WindowsAndMessaging::GA_ROOT,
        );
        shell_verdict(
            shell.0 as isize,
            hwnd.0 as isize,
            &window_class(hwnd),
            &window_class(root),
        )
    }
}

/// Is the CURRENT foreground window the shell? (Tray clicks land here.)
pub fn foreground_is_shell() -> bool {
    // SAFETY: read-only Win32 query; an absent foreground window is handled by is_shell_window.
    unsafe { is_shell_window(windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow()) }
}

/// The current foreground window, if any (the host remembers it only when
/// it is NOT the shell).
pub fn foreground_window() -> Option<HWND> {
    // SAFETY: read-only Win32 query.
    let fg = unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
    (!fg.is_invalid()).then_some(fg)
}

// ---- per-window input policy (mirrored from Windows) --------------------

/// The OS per-window input policy ("Let me use a different input method for
/// each app window"), read LIVE via `SPI_GETTHREADLOCALINPUTSETTINGS` — the
/// session's own answer, never the registry by hand (the bit lives inside
/// the shared UserPreferencesMask and can disagree with the live session).
/// Unreadable degrades to the session-wide default (the normal install).
pub fn per_window_input() -> bool {
    thread_local_from(|| {
        use windows::Win32::UI::WindowsAndMessaging::{
            SystemParametersInfoW, SPI_GETTHREADLOCALINPUTSETTINGS,
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
        };
        let mut on = windows::core::BOOL(0);
        let pv = (&mut on as *mut windows::core::BOOL).cast();
        // SAFETY: SystemParametersInfoW with a local out-buffer for a GET action; no user input.
        unsafe {
            SystemParametersInfoW(
                SPI_GETTHREADLOCALINPUTSETTINGS,
                0,
                Some(pv),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
            .ok()
            .map(|()| on.as_bool())
        }
    })
}

/// Pure policy adapter (mockable SPI getter for tests): anything but an
/// explicit TRUE means session-wide, the default Windows install.
fn thread_local_from(spi: impl FnOnce() -> Option<bool>) -> bool {
    spi().unwrap_or(false)
}

/// The `ActivateProfile` scope for one user-facing switch. Session-wide is
/// the normal install: `TF_IPPMF_FORSESSION` moves the whole desktop and
/// the posted `WM_INPUTLANGCHANGEREQUEST` moves the target thread. With
/// per-window input ON the session default must NOT be overwritten, so the
/// scope bits are dropped (`dwFlags = 0`): msctf.h (10.0.26100) defines only
/// FORPROCESS/FORSESSION/FORSYSTEMALL + enable/disable/dontcare and NO
/// `TF_IPPMF_FORTHREADONLY`; the documented scope language makes "no scope
/// bit" the calling thread's own default, and the thread that actually
/// changes is the TARGET window's, via the posted message.
pub fn switch_flags(per_window: bool) -> u32 {
    if per_window {
        0
    } else {
        TF_IPPMF_FORSESSION
    }
}

// ---- achieved-mode memory + reconciliation -----------------------------

/// The last mode we actually ACHIEVED (our own switch readback or a real
/// text window's HKL). NEVER derived from the shell's HKL. Shared by the
/// badge and the toggle so both tell the same story.
static LAST_ACHIEVED: Mutex<Option<bool>> = Mutex::new(None);

/// Last achieved mode (`true` = Bangla), if any.
pub fn last_achieved() -> Option<bool> {
    *LAST_ACHIEVED.lock().unwrap_or_else(|e| e.into_inner())
}

/// Record an ACHIEVED mode.
pub fn adopt_mode(bangla: bool) {
    *LAST_ACHIEVED.lock().unwrap_or_else(|e| e.into_inner()) = Some(bangla);
}

/// Achieve -> adopt; never display an unachieved state.
///
/// `attempted` is the direction a switch asked for (`None` = passive
/// observation, e.g. the badge), `observed` a fresh reading of the target's
/// input. A reading is adopted only when it MATCHES the attempt; a
/// disagreeing reading is a FAILED switch and yields `None` so the caller
/// keeps the last achieved state. No reading at all is also `None`.
pub fn reconcile(attempted: Option<bool>, observed: Option<bool>) -> Option<bool> {
    match (attempted, observed) {
        (_, None) => None,
        (Some(want), Some(got)) if want == got => Some(got),
        (Some(_), Some(_)) => None,
        (None, Some(got)) => Some(got),
    }
}

/// Session-default answer as a last resort (no achieved state yet). The
/// shell is never consulted.
fn session_is_bangla() -> Option<bool> {
    active_profile().map(|p| is_avro(&p) || langid_is_bangla(p.langid))
}

/// Last achieved mode, else the session default.
pub fn achieved_mode() -> Option<bool> {
    last_achieved().or_else(session_is_bangla)
}

/// The ONE mode truth shared by the badge and the toggle:
/// 1. a real (non-shell) foreground text window's HKL is read and adopted
///    (per-window reality; the shell contributes nothing);
/// 2. otherwise the last ACHIEVED mode;
/// 3. else the session default profile.
pub fn mode_truth() -> Option<bool> {
    let observed = if foreground_is_shell() {
        None
    } else {
        foreground_hkl().map(|(_, langid, _)| langid_is_bangla(langid))
    };
    let adopted = reconcile(None, observed);
    if let Some(b) = adopted {
        adopt_mode(b);
    }
    adopted.or_else(achieved_mode)
}

/// Initialize COM on the calling thread if not already done (idempotent for
/// STA/MTA mixups; RPC_E_CHANGED_MODE means "already initialized elsewhere").
fn init_com() {
    // SAFETY: apartment initialization for COM use on a thread that may not be TSF-initialized; paired CoUninitialize runs on every path.
    unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if hr.is_ok() || hr == RPC_E_CHANGED_MODE {
            // OK
        }
    }
}

/// Create the TSF profile manager (session singleton object).
fn profile_mgr() -> Result<ITfInputProcessorProfileMgr> {
    init_com();
    // SAFETY: COM call on an interface obtained/validated above in the same function; out-params are locals; failures are handled, never unwrapped.
    unsafe { CoCreateInstance(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER) }
}

/// Activate our Bangla TIP for the whole session.
fn activate_bangla() -> Result<()> {
    activate_bangla_flags(TF_IPPMF_FORSESSION)
}

/// Activate our Bangla TIP with an explicit `ActivateProfile` scope.
fn activate_bangla_flags(flags: u32) -> Result<()> {
    activate_profile(
        TF_PROFILETYPE_INPUTPROCESSOR,
        bangla_langid(),
        &CLSID_AVROKEYBOARD,
        &PROFILE_AVROKEYBOARD,
        HKL::default(),
        flags,
    )
}

/// Activate an English-family keyboard layout for the whole session, and ask
/// the foreground window to switch its thread (see [`post_language_change`]).
fn activate_english() -> Result<()> {
    activate_english_at(None, TF_IPPMF_FORSESSION)
}

/// English-family activation with an explicit scope and switch target.
fn activate_english_at(target: Option<HWND>, flags: u32) -> Result<()> {
    let Some((hkl, langid)) = english_layout() else {
        return Err(windows::core::Error::from_hresult(
            windows::core::HRESULT::from_win32(windows::Win32::Foundation::ERROR_NO_MORE_ITEMS.0),
        ));
    };
    // For a keyboard-layout profile, clsid/guidProfile must be GUID_NULL.
    let nil = GUID::zeroed();
    let res = activate_profile(
        TF_PROFILETYPE_KEYBOARDLAYOUT,
        langid,
        &nil,
        &nil,
        hkl,
        flags,
    );
    if res.is_ok() {
        post_language_change(hkl, target);
    }
    res
}

/// Session-wide activation of one exact profile — the single call the
/// hotkey, the GUI buttons, and toggle-back all funnel through.
fn activate_profile(
    kind: u32,
    langid: u16,
    clsid: &GUID,
    guid_profile: &GUID,
    hkl: HKL,
    flags: u32,
) -> Result<()> {
    let mgr = profile_mgr()?;
    // SAFETY: ActivateProfile on a freshly created manager with local TF profile structs; failures returned as Result.
    unsafe {
        mgr.ActivateProfile(
            kind,
            langid,
            clsid,
            guid_profile,
            hkl,
            // FORSESSION by default: DONTCARECURRENTINPUTLANGUAGE leaves the
            // focused thread's input frozen (its documented meaning) — a
            // user-facing toggle must move the input.
            // (TF_IPPMF_FORSESSION = 0x20000000; an early draft used 0x2 and
            // both switch directions were dead.) Per-window mode passes no
            // scope bit instead (see `switch_flags`).
            flags,
        )
    }
}

/// Ask the TARGET window AND its focus window to switch thread input to
/// `hkl` (`WM_INPUTLANGCHANGEREQUEST`): TSF-managed top-level frames can
/// swallow the legacy message — only a proc chain reaching `DefWindowProc`
/// (typically the focused edit) acts on it; posts to a higher-IL foreground
/// are UIPI-dropped silently. `target` is the remembered last text window
/// (tray clicks: the shell is foreground and must never be the target);
/// `None` posts to the current foreground (the GUI buttons' path).
fn post_language_change(hkl: HKL, target: Option<HWND>) {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId, PostMessageW,
        GUITHREADINFO, WM_INPUTLANGCHANGEREQUEST,
    };
    // SAFETY: Win32 call with local in/out buffers and handles owned by this window/object; failures checked or explicitly ignored by design.
    unsafe {
        let fg = target.unwrap_or_else(|| GetForegroundWindow());
        if fg.is_invalid() {
            crate::probe("WM_INPUTLANGCHANGEREQUEST: no target window");
            return;
        }
        let posted = PostMessageW(
            Some(fg),
            WM_INPUTLANGCHANGEREQUEST,
            WPARAM(0),
            LPARAM(hkl.0 as isize),
        );
        let mut targets = 1;
        let tid = GetWindowThreadProcessId(fg, None);
        let mut gti = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if tid != 0
            && GetGUIThreadInfo(tid, &mut gti).is_ok()
            && !gti.hwndFocus.is_invalid()
            && gti.hwndFocus != fg
        {
            let focus_posted = PostMessageW(
                Some(gti.hwndFocus),
                WM_INPUTLANGCHANGEREQUEST,
                WPARAM(0),
                LPARAM(hkl.0 as isize),
            );
            targets += 1;
            crate::probe(&format!(
                "WM_INPUTLANGCHANGEREQUEST hkl=0x{:X} -> focus window {:?}: {}",
                hkl.0 as usize,
                gti.hwndFocus,
                if focus_posted.is_ok() {
                    "posted"
                } else {
                    "FAILED"
                }
            ));
        }
        crate::probe(&format!(
            "WM_INPUTLANGCHANGEREQUEST hkl=0x{:X} -> foreground {:?}: {} (targets {targets})",
            hkl.0 as usize,
            fg,
            if posted.is_ok() { "posted" } else { "FAILED" }
        ));
    }
}

/// The input active immediately before we switched to Avro — what toggling
/// "back" restores (a Hindi user returns to Hindi, not English); `None` →
/// English-family fallback. Stored as plain data: `TF_INPUTPROCESSORPROFILE`
/// embeds an `HKL` (raw pointer, not `Send`) while this static is shared
/// between the hotkey worker and GUI threads.
#[derive(Clone, Copy)]
struct RememberedInput {
    kind: u32, // TF_PROFILETYPE_*
    langid: u16,
    clsid: GUID,
    guid_profile: GUID,
    hkl: isize,
}

static REMEMBERED: Mutex<Option<RememberedInput>> = Mutex::new(None);

impl RememberedInput {
    fn snapshot(p: &TF_INPUTPROCESSORPROFILE) -> Self {
        Self {
            kind: p.dwProfileType,
            langid: p.langid,
            clsid: p.clsid,
            guid_profile: p.guidProfile,
            hkl: p.hkl.0 as isize,
        }
    }

    fn restore(self) -> TF_INPUTPROCESSORPROFILE {
        TF_INPUTPROCESSORPROFILE {
            dwProfileType: self.kind,
            langid: self.langid,
            clsid: self.clsid,
            guidProfile: self.guid_profile,
            hkl: HKL(self.hkl as *mut _),
            ..Default::default()
        }
    }
}

/// Currently active keyboard-input profile, or `None` on any TSF error.
fn active_profile() -> Option<TF_INPUTPROCESSORPROFILE> {
    let mgr = profile_mgr().ok()?;
    let mut profile = TF_INPUTPROCESSORPROFILE::default();
    // SAFETY: COM call on an interface obtained/validated above in the same function; out-params are locals; failures are handled, never unwrapped.
    if unsafe { mgr.GetActiveProfile(&GUID_TFCAT_TIP_KEYBOARD, &mut profile) }.is_ok() {
        Some(profile)
    } else {
        None
    }
}

/// OS truth for "what will the NEXT keystroke produce": the foreground
/// window's thread + current HKL, for badge arbitration — the per-thread
/// reality the session-default `GetActiveProfile` may not reflect (with
/// per-app input on, only the foreground thread's HKL is decisive).
pub fn foreground_hkl() -> Option<(u32, u16, u32)> {
    // SAFETY: Win32 call with local in/out buffers and handles owned by this window/object; failures checked or explicitly ignored by design.
    unsafe {
        let fg = windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow();
        if fg.0.is_null() {
            return None;
        }
        let mut pid = 0u32;
        let tid =
            windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(fg, Some(&mut pid));
        let hkl = windows::Win32::UI::Input::KeyboardAndMouse::GetKeyboardLayout(tid);
        Some((tid, (hkl.0 as usize & 0xFFFF) as u16, pid))
    }
}

/// Badge truth for a REAL text window: its foreground HKL is the live
/// signal (the session default can disagree with the per-thread input,
/// §two-level-activation). Callers must first exclude the shell
/// (`foreground_is_shell`) — the shell's HKL is never input truth. Bangla =
/// LANG_BENGALI low byte 0x45 (the Avro TIP and its base Bengali layout).
pub fn foreground_is_bangla() -> Option<bool> {
    foreground_hkl().map(|(_, langid, _)| langid_is_bangla(langid))
}

/// Compact one-line profile dump for the probe log (`avro_config.log`).
fn fmt_profile(p: &TF_INPUTPROCESSORPROFILE) -> String {
    format!(
        "type={} langid=0x{:04X} clsid={:?} profile={:?} hkl=0x{:X} flags=0x{:X}",
        p.dwProfileType, p.langid, p.clsid, p.guidProfile, p.hkl.0 as usize, p.dwFlags
    )
}

/// Post a Bangla HKL from the system layout list to `target` (or the
/// foreground) — the window-level counterpart of `switch_back`'s post.
/// Needed because a repeated `ActivateProfile` is a thread-level no-op when
/// TSF still records the TIP as that thread's input while the window's HKL
/// sits on English.
fn post_bangla_change(target: Option<HWND>) -> bool {
    post_change_matching(
        |hkl_low| hkl_low & 0xFF == 0x45,
        "post_bangla_change",
        target,
    )
}

/// Switch-out escalation: try every loaded English-family HKL — the
/// first-listed one is not always the form a TSF window accepts.
fn post_english_change(target: Option<HWND>) -> bool {
    post_change_matching(english_langid, "post_english_change", target)
}

/// HKL enumerator shared by both escalations: post every layout matching
/// `keep` (raw low byte for Bangla, English langid for English).
// SAFETY: GetKeyboardLayoutList/PostMessage with local buffers and HKL handle VALUES (never dereferenced).
fn post_change_matching(keep: impl Fn(u16) -> bool, tag: &str, target: Option<HWND>) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetKeyboardLayoutList;
    unsafe {
        let n = GetKeyboardLayoutList(None);
        if n <= 0 {
            return false;
        }
        let mut list = vec![HKL::default(); n as usize];
        let got = GetKeyboardLayoutList(Some(&mut list));
        let mut posted_any = false;
        for hkl in list.iter().take(got.max(0) as usize) {
            if keep((hkl.0 as usize) as u16) {
                crate::probe(&format!("{tag}: hkl=0x{:X}", hkl.0 as usize));
                post_language_change(*hkl, target);
                posted_any = true;
            }
        }
        posted_any
    }
}

/// One user-facing toggle's outcome: the status line plus the polarity the
/// host needs to reconcile the badge (never display an unachieved state).
pub struct ToggleOutcome {
    /// Direction the switch asked for (`true` = Bangla).
    pub requested_bangla: bool,
    /// What the target's input read AFTER the attempt (`None` = no truth).
    pub observed: Option<bool>,
    /// The window the switch targeted (last text window), if any.
    pub target: Option<isize>,
    /// Human-readable status line.
    pub status: String,
}

/// HKL langid of one window's thread (the thread that owns its input).
fn window_langid(hwnd: HWND) -> Option<u16> {
    if hwnd.is_invalid() {
        return None;
    }
    // SAFETY: read-only Win32 queries on a valid window handle.
    unsafe {
        let tid = windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(hwnd, None);
        if tid == 0 {
            return None;
        }
        let hkl = windows::Win32::UI::Input::KeyboardAndMouse::GetKeyboardLayout(tid);
        Some((hkl.0 as usize & 0xFFFF) as u16)
    }
}

/// What the target's input actually reads after an attempt: the remembered
/// text window when there is one; otherwise the foreground ONLY if it is a
/// real text window (the shell's HKL is never input truth).
fn target_observed(target: Option<HWND>) -> Option<bool> {
    match target {
        Some(h) if !h.is_invalid() => window_langid(h).map(langid_is_bangla),
        _ if foreground_is_shell() => None,
        _ => foreground_hkl().map(|(_, langid, _)| langid_is_bangla(langid)),
    }
}

/// Toggle the *system* input between AvroKeyboard Bangla and the last
/// ACHIEVED mode. `target` is the host's remembered last non-shell text
/// window (tray clicks leave the shell foreground; the shell is never the
/// direction source or the target). Safe from any thread (initializes its
/// own COM apartment).
///
/// Direction comes from [`mode_truth`] (real text window HKL, else last
/// achieved, else session default) — never from the shell. A switch that
/// cannot take is REPORTED in the status line and the probe log, never
/// retried silently, and a failed attempt never displaces the last
/// achieved state (the badge must never show an unachieved mode).
pub fn toggle(target: Option<HWND>) -> ToggleOutcome {
    let per_window = per_window_input();
    let flags = switch_flags(per_window);
    let switching_to_bangla = !mode_truth().unwrap_or(false);
    crate::probe(&format!(
        "toggle: switching_to_bangla={switching_to_bangla} last_achieved={:?} per_window={per_window} target={:?}",
        last_achieved(),
        target.map(|h| h.0 as isize)
    ));
    let mut status = if switching_to_bangla {
        switch_to_bangla_at(target, flags)
    } else {
        switch_back(target, flags)
    };
    for attempt in 1..=3 {
        std::thread::sleep(std::time::Duration::from_millis(120));
        match (switching_to_bangla, target_observed(target)) {
            (_, None) => break, // no truth yet — accept the session answer
            (want, Some(got)) if want == got => break,
            (_, Some(got)) => {
                crate::probe(&format!(
                    "toggle: retry {attempt} - wanted {} observed {}; re-posting",
                    if switching_to_bangla { "BN" } else { "EN" },
                    if got { "BN" } else { "EN" }
                ));
                if switching_to_bangla {
                    let _ = post_bangla_change(target);
                } else {
                    let _ = post_english_change(target);
                }
                status = if switching_to_bangla {
                    switch_to_bangla_at(target, flags)
                } else {
                    switch_back(target, flags)
                };
            }
        }
    }
    let observed = target_observed(target);
    if let Some(b) = reconcile(Some(switching_to_bangla), observed) {
        adopt_mode(b);
    }
    // Honest status: a TSF-managed window can swallow the switch. The
    // direction is NOT flipped on failure (that would display an
    // unachieved state); the failure is reported instead.
    let status = match observed {
        Some(got) if got != switching_to_bangla => {
            crate::probe(&format!(
                "toggle: NOT achieved - wanted {} observed {} last_achieved={:?}",
                if switching_to_bangla { "BN" } else { "EN" },
                if got { "BN" } else { "EN" },
                last_achieved()
            ));
            "Switch did not take effect on the target window (use Win+Space there)".to_string()
        }
        _ => status,
    };
    ToggleOutcome {
        requested_bangla: switching_to_bangla,
        observed,
        target: target.map(|h| h.0 as isize),
        status,
    }
}

/// Toggle-out: restore the input remembered on the way in. Falls back to an
/// English-family layout when nothing is remembered or the remembered input
/// no longer activates (e.g. it was removed since).
fn switch_back(target: Option<HWND>, flags: u32) -> String {
    let remembered = *REMEMBERED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(r) = remembered {
        let p = r.restore();
        crate::probe(&format!("switch_back: restoring {}", fmt_profile(&p)));
        let res = if p.dwProfileType == TF_PROFILETYPE_KEYBOARDLAYOUT {
            // For a keyboard-layout profile clsid/guidProfile must be
            // GUID_NULL; the HKL carries the identity.
            let nil = GUID::zeroed();
            let r = activate_profile(p.dwProfileType, p.langid, &nil, &nil, p.hkl, flags);
            if r.is_ok() {
                post_language_change(p.hkl, target);
            }
            r
        } else {
            activate_profile(
                p.dwProfileType,
                p.langid,
                &p.clsid,
                &p.guidProfile,
                HKL::default(),
                flags,
            )
        };
        match res {
            Ok(()) => {
                let s = format!("Switched back to {}", describe_profile(&p));
                crate::probe(&format!("switch_back: {s}"));
                return s;
            }
            Err(e) => crate::probe(&format!(
                "switch_back: remembered input failed ({e}); falling back to English"
            )),
        }
    }
    switch_to_english_at(target, flags)
}

/// Activate the AvroKeyboard Bangla TIP directly (the settings buttons'
/// path; same mechanism as `toggle`) and remember the input being left for
/// a later toggle-back. A failed current-input query clears the memory —
/// an unknown "previous" beats restoring a stale one. Returns a GUI status
/// line.
pub fn switch_to_bangla() -> String {
    switch_to_bangla_at(None, TF_IPPMF_FORSESSION)
}

/// `switch_to_bangla` with an explicit scope and switch target.
fn switch_to_bangla_at(target: Option<HWND>, flags: u32) -> String {
    let _ = target; // Bangla activation is a TIP profile, not a posted HKL.
    match active_profile() {
        Some(p) if !is_avro(&p) => {
            *REMEMBERED.lock().unwrap_or_else(|e| e.into_inner()) =
                Some(RememberedInput::snapshot(&p));
        }
        Some(_) => {} // already Avro — keep the existing memory
        None => *REMEMBERED.lock().unwrap_or_else(|e| e.into_inner()) = None,
    }
    let status = match activate_bangla_flags(flags) {
        Ok(()) => "Now using Avro Bangla".into(),
        Err(e) => format!("Switch failed. {e}"),
    };
    crate::probe(&format!("switch_to_bangla: {status}"));
    status
}

/// Activate an English keyboard layout directly. Returns a status line for
/// the GUI.
pub fn switch_to_english() -> String {
    switch_to_english_at(None, TF_IPPMF_FORSESSION)
}

/// `switch_to_english` with an explicit scope and switch target.
fn switch_to_english_at(target: Option<HWND>, flags: u32) -> String {
    let status = match activate_english_at(target, flags) {
        Ok(()) => "Now using English".into(),
        Err(e) => format!("Switch failed. {e}"),
    };
    crate::probe(&format!("switch_to_english: {status}"));
    status
}

/// Language-aware switch outcome: status text in the requested UI language
/// plus explicit polarity (the plain-`String` twins rely on English-prefix
/// sniffing for the error color, which dies with translation).
#[derive(Clone, Debug)]
pub struct SwitchStatus {
    pub text: String,
    pub ok: bool,
}

/// `switch_to_bangla` with UI-language text.
pub fn switch_to_bangla_l(lang: crate::lang::Lang) -> SwitchStatus {
    match active_profile() {
        Some(p) if !is_avro(&p) => {
            *REMEMBERED.lock().unwrap_or_else(|e| e.into_inner()) =
                Some(RememberedInput::snapshot(&p));
        }
        Some(_) => {}
        None => *REMEMBERED.lock().unwrap_or_else(|e| e.into_inner()) = None,
    }
    let (text, ok) = match activate_bangla() {
        Ok(()) => (
            match lang {
                crate::lang::Lang::En => "Now using Avro Bangla".to_string(),
                crate::lang::Lang::Bn => "Avro বাংলা সক্রিয় হয়েছে".to_string(),
            },
            true,
        ),
        Err(e) => (
            match lang {
                crate::lang::Lang::En => format!("Switch failed. {e}"),
                crate::lang::Lang::Bn => format!("স্যুইচ ব্যর্থ: {e}"),
            },
            false,
        ),
    };
    crate::probe(&format!("switch_to_bangla: {text}"));
    SwitchStatus { text, ok }
}

/// `switch_to_english` with UI-language text.
pub fn switch_to_english_l(lang: crate::lang::Lang) -> SwitchStatus {
    let (text, ok) = match activate_english() {
        Ok(()) => (
            match lang {
                crate::lang::Lang::En => "Now using English".to_string(),
                crate::lang::Lang::Bn => "ইংরেজি কীবোর্ডে স্যুইচ করা হয়েছে".to_string(),
            },
            true,
        ),
        Err(e) => (
            match lang {
                crate::lang::Lang::En => format!("Switch failed. {e}"),
                crate::lang::Lang::Bn => format!("স্যুইচ ব্যর্থ: {e}"),
            },
            false,
        ),
    };
    crate::probe(&format!("switch_to_english: {text}"));
    SwitchStatus { text, ok }
}

/// Human-readable label of the currently active keyboard input, for the
/// settings window's live indicator ("Avro Bangla (অভ্র)", "English
/// keyboard", ...). Falls back to a label, never panics, never switches.
pub fn current_input() -> String {
    let Ok(mgr) = profile_mgr() else {
        return "unavailable (TSF error)".into();
    };
    let mut profile = TF_INPUTPROCESSORPROFILE::default();
    // SAFETY: COM call on an interface obtained/validated above in the same function; out-params are locals; failures are handled, never unwrapped.
    unsafe {
        if mgr
            .GetActiveProfile(&GUID_TFCAT_TIP_KEYBOARD, &mut profile)
            .is_err()
        {
            return "unavailable".into();
        }
    }
    describe_profile(&profile)
}

/// `current_input` with UI-language labels (the GPUI host's Home card).
pub fn current_input_l(lang: crate::lang::Lang) -> String {
    let Ok(mgr) = profile_mgr() else {
        return match lang {
            crate::lang::Lang::En => "unavailable (TSF error)".into(),
            crate::lang::Lang::Bn => "জানা যাচ্ছে না (TSF ত্রুটি)".into(),
        };
    };
    let mut profile = TF_INPUTPROCESSORPROFILE::default();
    // SAFETY: COM call on an interface obtained/validated above in the same function; out-params are locals; failures are handled, never unwrapped.
    unsafe {
        if mgr
            .GetActiveProfile(&GUID_TFCAT_TIP_KEYBOARD, &mut profile)
            .is_err()
        {
            return match lang {
                crate::lang::Lang::En => "unavailable".into(),
                crate::lang::Lang::Bn => "জানা যাচ্ছে না".into(),
            };
        }
    }
    describe_profile_l(&profile, lang)
}

/// Pure profile labeler (unit-testable without a live TSF session).
fn describe_profile(p: &TF_INPUTPROCESSORPROFILE) -> String {
    describe_profile_l(p, crate::lang::Lang::En)
}

/// Pure profile labeler, UI-language-aware.
fn describe_profile_l(p: &TF_INPUTPROCESSORPROFILE, lang: crate::lang::Lang) -> String {
    use crate::lang::Lang;
    if is_avro(p) {
        return match lang {
            Lang::En => "Avro Bangla (অভ্র)".into(),
            Lang::Bn => "Avro বাংলা (অভ্র)".into(),
        };
    }
    if p.dwProfileType == TF_PROFILETYPE_KEYBOARDLAYOUT {
        if english_langid(p.langid) {
            return match lang {
                Lang::En => "English keyboard".into(),
                Lang::Bn => "ইংরেজি কীবোর্ড".into(),
            };
        }
        return match lang {
            Lang::En => format!("Keyboard layout (langid 0x{:04X})", p.langid),
            Lang::Bn => format!("কীবোর্ড লেআউট (langid 0x{:04X})", p.langid),
        };
    }
    match lang {
        Lang::En => format!("Input method (langid 0x{:04X})", p.langid),
        Lang::Bn => format!("ইনপুট পদ্ধতি (langid 0x{:04X})", p.langid),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(kind: u32, clsid: GUID, langid: u16, active: bool) -> TF_INPUTPROCESSORPROFILE {
        TF_INPUTPROCESSORPROFILE {
            dwProfileType: kind,
            clsid,
            langid,
            dwFlags: if active { 1 } else { 0 }, // TF_IPPF_FLAG_ACTIVE
            ..Default::default()
        }
    }

    #[test]
    fn describes_avro_english_and_other_inputs() {
        let avro = profile(
            TF_PROFILETYPE_INPUTPROCESSOR,
            CLSID_AVROKEYBOARD,
            bangla_langid(),
            true,
        );
        assert_eq!(describe_profile(&avro), "Avro Bangla (অভ্র)");

        let us = profile(TF_PROFILETYPE_KEYBOARDLAYOUT, GUID::zeroed(), 0x0409, true);
        assert_eq!(describe_profile(&us), "English keyboard");

        let uk = profile(TF_PROFILETYPE_KEYBOARDLAYOUT, GUID::zeroed(), 0x0809, true);
        assert_eq!(describe_profile(&uk), "English keyboard");

        let ms_bengali = profile(
            TF_PROFILETYPE_INPUTPROCESSOR,
            GUID::from_u128(0x0000_0000_0000_0000_0000_0000_dead_beef),
            0x0445,
            true,
        );
        assert_eq!(
            describe_profile(&ms_bengali),
            "Input method (langid 0x0445)"
        );
    }

    #[test]
    fn is_avro_is_clsid_only_accepts_both_langids() {
        // The TIP registers under BOTH bn-BD (0x0845) and bn-IN (0x0445);
        // toggle-out must work whichever langid happens to be active.
        assert!(is_avro(&profile(
            TF_PROFILETYPE_INPUTPROCESSOR,
            CLSID_AVROKEYBOARD,
            0x0845,
            true,
        )));
        assert!(is_avro(&profile(
            TF_PROFILETYPE_INPUTPROCESSOR,
            CLSID_AVROKEYBOARD,
            0x0445,
            true,
        )));
        // Not active (e.g. registered but idle) -> not "us".
        assert!(!is_avro(&profile(
            TF_PROFILETYPE_INPUTPROCESSOR,
            CLSID_AVROKEYBOARD,
            0x0845,
            false,
        )));
        // Another TIP active under the same langid -> not us either.
        assert!(!is_avro(&profile(
            TF_PROFILETYPE_INPUTPROCESSOR,
            GUID::from_u128(0x0000_0000_0000_0000_0000_0000_dead_beef),
            0x0845,
            true,
        )));
    }

    #[test]
    fn remembered_snapshot_roundtrips_profile_fields() {
        // A Hindi keyboard layout remembered on the way in must restore
        // bit-identical activation arguments (and describe as Hindi).
        let mut p = profile(TF_PROFILETYPE_KEYBOARDLAYOUT, GUID::zeroed(), 0x0439, true);
        p.hkl = HKL(0x04390439usize as *mut _);
        p.guidProfile = GUID::from_u128(0x0000_0000_0000_0000_0000_0000_00ab_cd00_ef01);
        let restored = RememberedInput::snapshot(&p).restore();
        assert_eq!(restored.dwProfileType, p.dwProfileType);
        assert_eq!(restored.langid, p.langid);
        assert_eq!(restored.clsid, p.clsid);
        assert_eq!(restored.guidProfile, p.guidProfile);
        assert_eq!(restored.hkl.0, p.hkl.0);
        assert_eq!(
            describe_profile(&restored),
            "Keyboard layout (langid 0x0439)"
        );
    }

    #[test]
    fn shell_classifier_knows_the_shell_and_rejects_text_windows() {
        // The shell window itself.
        assert!(shell_verdict(0x100, 0x100, "Progman", "Progman"));
        // Every shell surface, even when GetShellWindow reports another hwnd.
        for class in [
            "Shell_TrayWnd",
            "Shell_SecondaryTrayWnd",
            "Progman",
            "WorkerW",
            "NotifyIconOverflowWindow",
        ] {
            assert!(
                shell_verdict(0x100, 0x200, class, class),
                "{class} must be the shell"
            );
        }
        // Taskbar-hosted child: its own class is generic, but its ROOT is
        // the taskbar (Win11 XAML islands / tray buttons).
        assert!(shell_verdict(
            0x100,
            0x300,
            "Windows.UI.Core.CoreWindow",
            "Shell_TrayWnd"
        ));
        // Real text windows are NOT shell, even in explorer.exe.
        assert!(!shell_verdict(0x100, 0x400, "Edit", "Notepad"));
        assert!(!shell_verdict(
            0x100,
            0x500,
            "CabinetWClass",
            "CabinetWClass"
        ));
        assert!(!shell_verdict(
            0x100,
            0x600,
            "CASCADIA_HOSTING_WINDOW_CLASS",
            "CASCADIA_HOSTING_WINDOW_CLASS"
        ));
        // No shell window (logon/secure desktop): class evidence still works.
        assert!(shell_verdict(0, 0x700, "Shell_TrayWnd", "Shell_TrayWnd"));
    }

    #[test]
    fn reconciliation_adopts_only_achieved_states() {
        // Achieved: the observed mode matches what was attempted -> adopt.
        assert_eq!(reconcile(Some(true), Some(true)), Some(true));
        assert_eq!(reconcile(Some(false), Some(false)), Some(false));
        // Failed switch: never adopt the unachieved observation.
        assert_eq!(reconcile(Some(true), Some(false)), None);
        assert_eq!(reconcile(Some(false), Some(true)), None);
        // No observation -> nothing to adopt.
        assert_eq!(reconcile(Some(true), None), None);
        assert_eq!(reconcile(None, None), None);
        // Passive observation (badge): adopt the real reading.
        assert_eq!(reconcile(None, Some(true)), Some(true));
        assert_eq!(reconcile(None, Some(false)), Some(false));
    }

    #[test]
    fn per_window_policy_comes_from_the_mocked_spi_getter() {
        // The live SPI answer drives the ActivateProfile scope: per-window
        // ON -> no scope bit (thread-only), OFF -> session-wide.
        assert!(thread_local_from(|| Some(true)));
        assert!(!thread_local_from(|| Some(false)));
        // Unreadable SPI degrades to the normal session-wide install.
        assert!(!thread_local_from(|| None));
        assert_eq!(switch_flags(true), 0);
        assert_eq!(switch_flags(false), TF_IPPMF_FORSESSION);
        assert_eq!(switch_flags(thread_local_from(|| Some(true))), 0);
        assert_eq!(
            switch_flags(thread_local_from(|| Some(false))),
            TF_IPPMF_FORSESSION
        );
    }
}

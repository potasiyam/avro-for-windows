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
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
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

/// Classes that ARE the shell on their own: the desktop, both taskbars,
/// their flyouts and thumbnail host. Foreground input on any of these says
/// nothing about the user's text input — a TSF-managed shell ignores posted
/// language changes, so it can never be the toggle's direction source or
/// target.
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
    "Shell_InputSwitchTopLevelWindow",
];

/// Classes shared by the shell and real apps (Win11/UWP shell surfaces):
/// only the shell PROCESS makes them shell, never the class alone.
const SHELL_PROCESS_CLASSES: &[&str] = &[
    "Windows.UI.Core.CoreWindow",
    "ApplicationFrameWindow",
    "Windows.UI.Composition.DesktopWindowContentBridge",
    "XamlExplorerHostIslandWindow",
];

/// Processes that host shell UI surfaces: Start, Search, the notification
/// center / flyouts. Their windows must be shell even when their class is
/// shared with real apps. explorer.exe is deliberately NOT listed: it also
/// owns real text windows (file-manager views), so it stays gated by the
/// shell-pid + class check.
const SHELL_HOST_EXES: &[&str] = &[
    "StartMenuExperienceHost.exe",
    "SearchHost.exe",
    "ShellHost.exe",
    "ShellExperienceHost.exe",
    "TextInputHost.exe",
];

/// Does this image path belong to a shell-host process? (Case-insensitive,
/// file name only.)
fn exe_is_shell_host(path: &str) -> bool {
    let name = path
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(path)
        .to_ascii_lowercase();
    SHELL_HOST_EXES
        .iter()
        .any(|e| e.eq_ignore_ascii_case(&name))
}

fn class_is_shell(class: &str) -> bool {
    SHELL_CLASSES.iter().any(|c| class.eq_ignore_ascii_case(c))
}

fn class_is_shell_process(class: &str) -> bool {
    SHELL_PROCESS_CLASSES
        .iter()
        .any(|c| class.eq_ignore_ascii_case(c))
}

/// Pure classifier core (unit-testable): the shell window itself, a strong
/// shell class, a window whose ROOT ancestor is one (taskbar-hosted
/// buttons/XAML islands are children of `Shell_TrayWnd`), a shell-owned
/// surface of a class the shell shares with real apps, or a window hosted by
/// one of the shell-host processes (Start/Search/ShellHost/...).
fn shell_verdict(
    shell_hwnd: isize,
    hwnd: isize,
    class: &str,
    root_class: &str,
    same_process_as_shell: bool,
    shell_host_process: bool,
) -> bool {
    (shell_hwnd != 0 && hwnd == shell_hwnd)
        || class_is_shell(class)
        || class_is_shell(root_class)
        || (same_process_as_shell
            && (class_is_shell_process(class) || class_is_shell_process(root_class)))
        || shell_host_process
}

fn window_class(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    // SAFETY: GetClassNameW writes into a local fixed buffer bounded by its length; 0 means "no window/class".
    let n = unsafe { windows::Win32::UI::WindowsAndMessaging::GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

fn window_pid(hwnd: HWND) -> u32 {
    if hwnd.is_invalid() {
        return 0;
    }
    let mut pid = 0u32;
    // SAFETY: read-only query; the pid out-pointer is a local.
    unsafe {
        windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    pid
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
        let shell_pid = window_pid(shell);
        let shell_host = process_image_name(window_pid(hwnd))
            .map(|name| exe_is_shell_host(&name))
            .unwrap_or(false);
        shell_verdict(
            shell.0 as isize,
            hwnd.0 as isize,
            &window_class(hwnd),
            &window_class(root),
            shell_pid != 0 && shell_pid == window_pid(hwnd),
            shell_host,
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

/// One window's input identity and live HKL. `focus` is the thread's
/// `hwndFocus` (the window that actually reaches DefWindowProc for a posted
/// language change).
#[derive(Clone, Copy, Debug)]
pub struct InputState {
    pub hwnd: isize,
    pub tid: u32,
    pub pid: u32,
    pub focus: isize,
    pub langid: u16,
}

impl InputState {
    /// Bangla HKL? NOTE: a Bengali HKL can also be Microsoft Bangla, so this
    /// is the HKL leg only; the TIP announce (`active_tids` in the host) is
    /// the other leg of the combined truth.
    pub fn bangla(&self) -> bool {
        langid_is_bangla(self.langid)
    }
}

/// GUITHREADINFO.hwndFocus of `tid` (0 when unavailable).
fn focus_of(tid: u32) -> isize {
    use windows::Win32::UI::WindowsAndMessaging::{GetGUIThreadInfo, GUITHREADINFO};
    let mut gti = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: GetGUIThreadInfo fills a local struct sized by cbSize for a thread id we were given.
    let ok = unsafe { GetGUIThreadInfo(tid, &mut gti) }.is_ok();
    if ok {
        gti.hwndFocus.0 as isize
    } else {
        0
    }
}

/// Snapshot one window's thread input (identity + focus + live HKL).
pub fn window_input(hwnd: HWND) -> Option<InputState> {
    if hwnd.is_invalid() {
        return None;
    }
    let mut pid = 0u32;
    // SAFETY: read-only queries on a live window handle; out-pointers are locals.
    let tid = unsafe {
        windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(hwnd, Some(&mut pid))
    };
    if tid == 0 {
        return None;
    }
    // SAFETY: GetKeyboardLayout takes a thread id and returns an HKL value (never dereferenced).
    let hkl = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetKeyboardLayout(tid) };
    Some(InputState {
        hwnd: hwnd.0 as isize,
        tid,
        pid,
        focus: focus_of(tid),
        langid: (hkl.0 as usize & 0xFFFF) as u16,
    })
}

/// Is `hwnd` one of OUR windows (host window, mode pill, settings app) or
/// owned by one of our processes? Such a window must never be remembered as
/// the user's text target.
fn is_own_window(hwnd: HWND) -> bool {
    let class = window_class(hwnd);
    // The pill class carries a per-DLL-load suffix ("AvroKeyboardModePillW_
    // <load base>"), so match the stem as a prefix.
    if class.eq_ignore_ascii_case("AvroKeyboardHostWindow")
        || class
            .to_ascii_lowercase()
            .starts_with("avrokeyboardmodepillw")
    {
        return true;
    }
    // File name only (as `exe_is_shell_host` does): the install DIRECTORY
    // may legitimately contain "avrokeyboard" for unrelated apps (e.g. a
    // portable editor under C:\Tools\AvroKeyboard\), and matching the full
    // path would make those windows unrememberable text targets.
    process_image_name(window_pid(hwnd))
        .map(|path| {
            path.rsplit(['\\', '/'])
                .next()
                .unwrap_or(&path)
                .to_ascii_lowercase()
                .contains("avrokeyboard")
        })
        .unwrap_or(false)
}

/// Full image path of `pid` (best-effort; a dead/protected process is `None`).
fn process_image_name(pid: u32) -> Option<String> {
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    if pid == 0 {
        return None;
    }
    // SAFETY: OpenProcess with query-only rights on a caller-supplied pid; the handle is closed on every path and the name buffer is local.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let res = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut len,
        );
        let _ = windows::Win32::Foundation::CloseHandle(handle);
        res.ok()?;
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }
}

/// Identity check for a remembered window (pure, unit-testable): HWNDs are
/// RECYCLED, so the hwnd alone is never trusted at use time. tid+pid covers
/// input identity (HKL/focus are per-thread); the class adds a cheap check
/// against same-thread recycling.
#[allow(clippy::too_many_arguments)]
fn identity_ok(
    is_window: bool,
    live_tid: u32,
    live_pid: u32,
    want_tid: u32,
    want_pid: u32,
    class_matches: bool,
    shell: bool,
) -> bool {
    is_window && !shell && class_matches && live_tid == want_tid && live_pid == want_pid
}

/// The remembered last non-shell text window. HWNDs are recycled, so every
/// use revalidates `(hwnd, tid, pid, class)` and re-reads the live HKL.
#[derive(Clone, Debug)]
pub struct TextTarget {
    pub hwnd: isize,
    pub tid: u32,
    pub pid: u32,
    /// Class name at capture time: an extra identity bit for HWND recycling
    /// within the same process AND thread.
    pub class: String,
}

impl TextTarget {
    /// Capture a foreground window as the target. Rejects the shell (incl.
    /// shell-hosted processes) and our own windows (host, mode pill,
    /// settings app).
    pub fn capture(hwnd: HWND) -> Option<Self> {
        if hwnd.is_invalid() || is_shell_window(hwnd) || is_own_window(hwnd) {
            return None;
        }
        let state = window_input(hwnd)?;
        Some(Self {
            hwnd: state.hwnd,
            tid: state.tid,
            pid: state.pid,
            class: window_class(hwnd),
        })
    }

    pub fn hwnd(&self) -> HWND {
        HWND(self.hwnd as *mut _)
    }

    /// Still the SAME window/thread/process/class (and not the shell)?
    pub fn validate(&self) -> bool {
        let hwnd = self.hwnd();
        // SAFETY: IsWindow/GetWindowThreadProcessId on a possibly-dead handle are safe queries.
        let (is_window, live_tid, live_pid) = unsafe {
            (
                windows::Win32::UI::WindowsAndMessaging::IsWindow(Some(hwnd)).as_bool(),
                windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(hwnd, None),
                window_pid(hwnd),
            )
        };
        identity_ok(
            is_window,
            live_tid,
            live_pid,
            self.tid,
            self.pid,
            window_class(hwnd) == self.class,
            is_shell_window(hwnd),
        )
    }
}

/// Pure source-selection core (unit-testable): a VALIDATED remembered target
/// wins even while the shell is foreground; the shell NEVER contributes;
/// with no valid target only a real foreground is used.
fn text_source(
    target: Option<&TextTarget>,
    target_valid: bool,
    foreground_is_shell: bool,
    foreground: Option<HWND>,
) -> Option<HWND> {
    match target {
        Some(t) if target_valid => Some(t.hwnd()),
        _ if foreground_is_shell => None,
        _ => foreground,
    }
}

/// The ONE input source for badge, tooltip and toggle: the remembered text
/// window when it is still valid, else the foreground ONLY if that is a
/// real (non-shell, non-own) window. The shell never contributes.
pub fn input_state(target: Option<&TextTarget>) -> Option<InputState> {
    let hwnd = text_source(
        target,
        target.map(TextTarget::validate).unwrap_or(false),
        foreground_is_shell(),
        foreground_window(),
    )?;
    if is_shell_window(hwnd) || is_own_window(hwnd) {
        return None;
    }
    window_input(hwnd)
}

// ---- per-window input policy (mirrored from Windows) --------------------

/// The OS per-window input policy ("Let me use a different input method for
/// each app window"), read LIVE via `SPI_GETTHREADLOCALINPUTSETTINGS` on
/// every call (never cached: it is a live global preference). It is
/// REPORTED, not used to choose the activation scope: see [`switch_flags`].
pub fn per_window_input() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SPI_GETTHREADLOCALINPUTSETTINGS, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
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
        .unwrap_or(false)
    }
}

/// The `ActivateProfile` scope for one user-facing switch: ALWAYS
/// `TF_IPPMF_FORSESSION`.
///
/// A thread-scoped flag cannot express "switch the remembered window's
/// thread": `ActivateProfile` runs on the HOST's UI thread and
/// `ITfInputProcessorProfileMgr` has no cross-process/cross-thread
/// activation. msctf.h (10.0.26100) defines only FORPROCESS/FORSESSION/
/// FORSYSTEMALL + enable/disable/dontcare and NO `TF_IPPMF_FORTHREADONLY`
/// (this was verified against the SDK header, and the earlier "pass 0"
/// idea was wrong for the same reason: no scope bit targets the CALLING
/// thread only). The target window's thread is reached ONLY by posting
/// `WM_INPUTLANGCHANGEREQUEST` to its hwnd and hwndFocus. FORSESSION keeps
/// our session default in both Windows scopes: with per-window input ON the
/// post moves the target thread; OFF, FORSESSION moves everything and the
/// post is harmless.
pub fn switch_flags() -> u32 {
    TF_IPPMF_FORSESSION
}

// ---- achieved-mode memory + reconciliation -----------------------------

/// The last mode we actually ACHIEVED (our own switch readback or a real
/// text window's HKL). NEVER derived from the shell's HKL. Shared by the
/// badge and the toggle so both tell the same story. It is a CACHE: Win+Space
/// fires no foreground event, so callers prefer live `InputState` whenever
/// a text window is available and use this only when the window/tid is gone.
static LAST_ACHIEVED: Mutex<Option<bool>> = Mutex::new(None);

/// Last achieved mode (`true` = Bangla), if any.
pub fn last_achieved() -> Option<bool> {
    *LAST_ACHIEVED.lock().unwrap_or_else(|e| e.into_inner())
}

/// Record an ACHIEVED mode.
pub fn adopt_mode(bangla: bool) {
    *LAST_ACHIEVED.lock().unwrap_or_else(|e| e.into_inner()) = Some(bangla);
}

/// Invalidate the cache (the global language sink fired: the HKL may have
/// moved under us with no foreground event). The next read goes live.
pub fn invalidate_achieved() {
    *LAST_ACHIEVED.lock().unwrap_or_else(|e| e.into_inner()) = None;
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

/// The ONE mode truth shared by the badge and the toggle, for `target`:
/// 1. live `InputState` of the remembered text window (or the foreground
///    text window when there is no valid target) is read and adopted — this
///    is what stays correct after Win+Space, which fires no foreground event;
/// 2. otherwise the last ACHIEVED mode;
/// 3. else the session default profile.
pub fn mode_truth_at(target: Option<&TextTarget>) -> Option<bool> {
    let observed = input_state(target).map(|s| s.bangla());
    let adopted = reconcile(None, observed);
    if let Some(b) = adopted {
        adopt_mode(b);
    }
    adopted.or_else(achieved_mode)
}

use crate::com::{init_com, ComApartment};

/// A TSF profile manager plus the COM apartment guard that keeps the calling
/// thread initialized while it is used.
struct ProfileManager {
    mgr: ITfInputProcessorProfileMgr,
    /// Declared AFTER `mgr` so it drops AFTER the interface is released:
    /// `CoUninitialize` must be the last COM call of the scope.
    _apartment: Option<ComApartment>,
}

impl std::ops::Deref for ProfileManager {
    type Target = ITfInputProcessorProfileMgr;

    fn deref(&self) -> &Self::Target {
        &self.mgr
    }
}

/// Create the TSF profile manager (session singleton object) for the calling
/// thread. Hold the returned value for as long as the manager is used:
/// dropping it releases the interface and then balances the thread's COM
/// apartment initialization.
fn profile_mgr() -> Result<ProfileManager> {
    let apartment = init_com();
    // SAFETY: COM call on the calling thread initialized above (or already
    // initialized by its owner); out-params are locals; failures are
    // propagated, never unwrapped.
    let mgr =
        unsafe { CoCreateInstance(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER) }?;
    Ok(ProfileManager {
        mgr,
        _apartment: apartment,
    })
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
/// (typically the focused edit) acts on it.
///
/// Elevation wording, precisely: `WM_INPUTLANGCHANGEREQUEST` (0x50) is below
/// `WM_USER`, so UIPI does NOT filter it by message range and `PostMessage`
/// can succeed to a higher-integrity window; an elevated TSF can still
/// ignore it. So the post's Ok is not proof of a switch: log the error and
/// trust only the `GetKeyboardLayout(tid)` readback.
///
/// `target` is the remembered last text window (tray clicks: the shell is
/// foreground and must never be the target); `None` posts to the current
/// foreground (the GUI buttons' path).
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
        // The shell is never a switch target. With an explicit target this
        // cannot happen; without one (GUI path) a shell foreground would
        // just swallow the post, so skip it honestly.
        if target.is_none() && is_shell_window(fg) {
            crate::probe("WM_INPUTLANGCHANGEREQUEST: shell foreground is not a target");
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
            "WM_INPUTLANGCHANGEREQUEST hkl=0x{:X} -> target {:?}: {} (targets {targets})",
            hkl.0 as usize,
            fg,
            match posted {
                Ok(()) => "posted".to_string(),
                Err(e) => format!("FAILED ({e})"),
            }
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

/// The foreground's full input snapshot (hwnd/tid/langid/pid/focus) in one
/// query pair, so callers do not repeat GetForegroundWindow +
/// GetGUIThreadInfo. `None` when nothing is foreground.
pub fn foreground_input() -> Option<InputState> {
    window_input(foreground_window()?)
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
    /// The combined truth disagreed but the HKL leg already reads the target:
    /// the window switched and only the TIP announce lags. The tray uses this
    /// to suppress the failure balloon; the verdict and the badge keep the
    /// combined truth (a TSF window can keep the TIP active under an English
    /// HKL, so HKL alone must never decide the mode).
    pub announce_lag: bool,
    /// Honest polarity + status text (the tray's balloon/report source).
    pub status: SwitchStatus,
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

/// HKL leg of the target's input after an attempt. The remembered window is
/// revalidated and read LIVE (Win+Space moves its HKL with no foreground
/// event, so a cached answer would be stale); without one, the foreground is
/// read ONLY if it is a real text window (the shell's HKL is never input
/// truth). This is the HKL leg only: `toggle` judges on the caller's
/// combined truth first (HKL + TIP announce), because a successful Bangla
/// switch in a TSF app leaves this leg at EN.
fn target_observed(target: Option<&TextTarget>) -> Option<bool> {
    match target {
        Some(t) if t.validate() => window_langid(t.hwnd()).map(langid_is_bangla),
        _ if foreground_is_shell() => None,
        _ => foreground_hkl().map(|(_, langid, _)| langid_is_bangla(langid)),
    }
}

/// Announce-lag detection for the failure balloon: the combined truth says
/// the switch did not take, but the HKL leg already reads the target - the
/// window switched and only the TIP announce lags. The balloon is suppressed
/// on this; the verdict (and the badge) keep the combined truth.
fn announce_lagged(observed: Option<bool>, want: bool, hkl_leg: Option<bool>) -> bool {
    matches!(observed, Some(got) if got != want) && hkl_leg == Some(want)
}

/// Toggle the *system* input between AvroKeyboard Bangla and the last
/// ACHIEVED mode. `target` is the host's remembered last non-shell text
/// window (tray clicks leave the shell foreground; the shell is never the
/// direction source or the target). `current` is the caller's combined truth
/// for that target (HKL leg + TIP announce); `observe` re-reads that same
/// combined truth after each attempt so the retry/status judgement is not
/// HKL-only. Safe from any thread (initializes its own COM apartment).
///
/// Direction never comes from the shell. A switch that cannot take is
/// REPORTED in the status line and the probe log, never retried silently,
/// and a failed attempt never displaces the last achieved state (the badge
/// must never show an unachieved mode).
pub fn toggle(
    target: Option<&TextTarget>,
    current: Option<bool>,
    observe: impl Fn() -> Option<bool>,
) -> ToggleOutcome {
    let per_window = per_window_input();
    let flags = switch_flags();
    let switching_to_bangla = !current.or_else(|| mode_truth_at(target)).unwrap_or(false);
    let target_hwnd = target.filter(|t| t.validate()).map(|t| t.hwnd());
    crate::probe(&format!(
        "toggle: switching_to_bangla={switching_to_bangla} current={current:?} last_achieved={:?} per_window={per_window} target={:?} tid={:?}",
        last_achieved(),
        target_hwnd.map(|h| h.0 as isize),
        target.map(|t| t.tid)
    ));
    // Combined truth (HKL + TIP announce) when the caller can provide it;
    // the HKL leg is the fallback. Never the shell.
    let judged = || observe().or_else(|| target_observed(target));
    let mut status = if switching_to_bangla {
        switch_to_bangla_at(target_hwnd, flags)
    } else {
        switch_back_status(target_hwnd, flags)
    };
    // The achieved target, not the requested direction: switching back can
    // land on a remembered BENGALI layout, where flipping the requested
    // direction would misjudge a successful switch as ignored and re-post
    // English. `switch_back_status` reports what it actually aimed at.
    let mut want = status.target_bangla;
    for attempt in 1..=3 {
        std::thread::sleep(std::time::Duration::from_millis(120));
        match (want, judged()) {
            (_, None) => break, // no truth yet - accept the session answer
            (w, Some(got)) if w == got => break,
            (_, Some(got)) => {
                crate::probe(&format!(
                    "toggle: retry {attempt} - wanted {} combined-observed {}; re-posting",
                    if want { "BN" } else { "EN" },
                    if got { "BN" } else { "EN" }
                ));
                if want {
                    // switch_to_bangla_at posts the Bangla HKL itself.
                    status = switch_to_bangla_at(target_hwnd, flags);
                } else {
                    // Symmetric escalation: re-activation alone cannot move a
                    // TSF-managed window - post every English HKL instead.
                    let _ = post_english_change(target_hwnd);
                    status = switch_back_status(target_hwnd, flags);
                }
                want = status.target_bangla;
            }
        }
    }
    let observed = judged();
    // Adopt against `want` (what the attempt actually aimed at), not the
    // requested direction: a switch-back may land on a remembered BENGALI
    // layout, where reconciling against `switching_to_bangla == false`
    // discards a successful switch and leaves LAST_ACHIEVED stale. The host
    // path already re-adopts via `reconcile_badge(Some(status.target_bangla))`.
    if let Some(b) = reconcile(Some(want), observed) {
        adopt_mode(b);
    }
    // Honest status: a TSF-managed window can swallow the switch. The
    // direction is NOT flipped on failure (that would display an
    // unachieved state); the failure is reported instead. The HKL leg only
    // gates the BALLOON (announce_lag): the verdict and the badge keep the
    // combined truth, because for a TSF window the HKL is the leg that lies.
    let announce_lag = announce_lagged(observed, want, target_observed(target));
    if matches!(observed, Some(got) if got != want) {
        // Two literal calls (not one runtime-composed string): the log gate
        // audits every literal in a log call, so a composed format hides the
        // branch strings from the allowlist review.
        if announce_lag {
            crate::probe(&format!(
                "toggle: NOT achieved - wanted {} combined-observed {} last_achieved={:?} (HKL already at target - announce lagging, balloon suppressed)",
                if want { "BN" } else { "EN" },
                observed.map(|g| if g { "BN" } else { "EN" }).unwrap_or("?"),
                last_achieved(),
            ));
        } else {
            crate::probe(&format!(
                "toggle: NOT achieved - wanted {} combined-observed {} last_achieved={:?}",
                if want { "BN" } else { "EN" },
                observed.map(|g| if g { "BN" } else { "EN" }).unwrap_or("?"),
                last_achieved(),
            ));
        }
    }
    let status = toggle_verdict(observed, want, status);
    ToggleOutcome {
        requested_bangla: switching_to_bangla,
        observed,
        target: target_hwnd.map(|h| h.0 as isize),
        announce_lag,
        status,
    }
}

/// [`toggle`] with the explicit outcome polarity the tray needs: `ok` is
/// false whenever the switch did not actually take (activation error, or
/// the window kept its own input), so a silent failure can be reported
/// instead of leaving the tray dead.
pub fn toggle_status() -> SwitchStatus {
    toggle(None, None, || None).status
}

/// [`toggle_status`] for a session-level switch (tray click / tray menu):
/// the foreground is the shell or the host's own hidden message window, not
/// the window the user will type in. The target selection already treats
/// the shell as non-truth (`input_state`), so this shares the same path.
pub fn toggle_status_session() -> SwitchStatus {
    toggle(None, None, || None).status
}

/// Final toggle verdict: a readable input that still disagrees with the
/// target means the window swallowed the switch, even when the session
/// activation reported success. Pure (the HKL read is the caller's).
fn toggle_verdict(
    observed: Option<bool>,
    target_bangla: bool,
    status: SwitchStatus,
) -> SwitchStatus {
    match observed {
        Some(bangla) if bangla != target_bangla => SwitchStatus {
            text: "Switch sent, but this window ignored it".to_string(),
            ok: false,
            failure: Some(SwitchFailure::Foreground),
            target_bangla,
        },
        _ => status,
    }
}

/// Toggle-out with polarity: restore the input remembered on the way in.
/// Falls back to an English-family layout when nothing is remembered or the
/// remembered input no longer activates (e.g. it was removed since).
fn switch_back_status(target: Option<HWND>, flags: u32) -> SwitchStatus {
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
                // Badge semantics: Bangla = Bengali langid (the remembered
                // input may itself be a Bengali layout, not Avro).
                return switched(s, true, (p.langid & 0xFF) == 0x45);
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
    switch_to_bangla_at(None, TF_IPPMF_FORSESSION).text
}

/// Keep the toggle-back memory current when the user moves the session by
/// Win+Space (the host calls this from the language sink): without it the
/// next Ctrl+F12 could restore a days-old snapshot instead of the language
/// the user just chose. Avro itself never overwrites the memory.
pub fn remember_current_if_not_avro() {
    if let Some(p) = active_profile() {
        if !is_avro(&p) {
            *REMEMBERED.lock().unwrap_or_else(|e| e.into_inner()) =
                Some(RememberedInput::snapshot(&p));
        }
    }
}

/// `switch_to_bangla` with an explicit scope and switch target.
fn switch_to_bangla_at(target: Option<HWND>, flags: u32) -> SwitchStatus {
    match active_profile() {
        Some(p) if !is_avro(&p) => {
            *REMEMBERED.lock().unwrap_or_else(|e| e.into_inner()) =
                Some(RememberedInput::snapshot(&p));
        }
        Some(_) => {} // already Avro — keep the existing memory
        None => *REMEMBERED.lock().unwrap_or_else(|e| e.into_inner()) = None,
    }
    let (text, ok) = match activate_bangla_flags(flags) {
        Ok(()) => ("Now using Avro Bangla".to_string(), true),
        Err(e) => (format!("Switch failed. {e}"), false),
    };
    // Activation is the SESSION half. The target window's thread is reached
    // only by the posted message (ActivateProfile cannot cross threads), so
    // post the Bangla HKL there too even when activation failed: the window
    // may still accept the layout.
    let posted = post_bangla_change(target);
    crate::probe(&format!("switch_to_bangla: {text} (posted={posted})"));
    switched(text, ok, true)
}

/// Activate an English keyboard layout directly. Returns a status line for
/// the GUI.
pub fn switch_to_english() -> String {
    switch_to_english_at(None, TF_IPPMF_FORSESSION).text
}

/// `switch_to_english` with an explicit scope and switch target.
fn switch_to_english_at(target: Option<HWND>, flags: u32) -> SwitchStatus {
    let (text, ok) = match activate_english_at(target, flags) {
        Ok(()) => ("Now using English".to_string(), true),
        Err(e) => (format!("Switch failed. {e}"), false),
    };
    crate::probe(&format!("switch_to_english: {text}"));
    switched(text, ok, false)
}

/// Why a switch attempt did not report success.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwitchFailure {
    /// The activation call itself failed: nothing was switched.
    Activate,
    /// The call succeeded but the foreground HKL kept its own input. This is
    /// evidence, not proof: the foreground may be a shell surface whose HKL
    /// does not follow a FORSESSION switch (the host re-judges it against
    /// the badge truth).
    Foreground,
}

/// Language-aware switch outcome: status text in the requested UI language
/// plus explicit polarity (the plain-`String` twins rely on English-prefix
/// sniffing for the error color, which dies with translation).
#[derive(Clone, Debug)]
pub struct SwitchStatus {
    pub text: String,
    /// The switch call succeeded AND no foreground evidence contradicted it.
    /// `failure` says why when false.
    pub ok: bool,
    /// `None` when `ok`; otherwise what made the attempt fail.
    pub failure: Option<SwitchFailure>,
    /// The Avro mode this attempt aimed at (badge semantics: Bangla =
    /// true). Callers that only see a shell HKL can show this instead of a
    /// stale foreground reading after a successful switch.
    pub target_bangla: bool,
}

/// `SwitchStatus` for one activation result.
fn switched(text: String, ok: bool, target_bangla: bool) -> SwitchStatus {
    SwitchStatus {
        text,
        ok,
        failure: (!ok).then_some(SwitchFailure::Activate),
        target_bangla,
    }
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
    switched(text, ok, true)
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
    switched(text, ok, false)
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
    fn toggle_verdict_flags_a_swallowed_switch() {
        let ok = switched("Now using English".into(), true, false);
        // No foreground truth, or the foreground already matches the target:
        // the session answer stands.
        assert!(toggle_verdict(None, false, ok.clone()).ok);
        assert!(toggle_verdict(Some(false), false, ok.clone()).ok);
        // A readable foreground still on the OLD input: the window swallowed
        // the switch, so the outcome is a failure even though activation said ok.
        let v = toggle_verdict(Some(true), false, ok);
        assert!(!v.ok);
        assert_eq!(v.failure, Some(SwitchFailure::Foreground));
        assert!(!v.target_bangla);
        assert_eq!(v.text, "Switch sent, but this window ignored it");
    }

    #[test]
    fn announce_lag_needs_disagreement_and_a_matching_hkl() {
        // Wanted EN; combined truth says BN; HKL says EN -> announce lags,
        // suppress the balloon (but never the verdict).
        assert!(announce_lagged(Some(true), false, Some(false)));
        // HKL ALSO says BN -> a genuine swallowed switch, no suppression.
        assert!(!announce_lagged(Some(true), false, Some(true)));
        // No disagreement, or no HKL truth: unchanged.
        assert!(!announce_lagged(Some(false), false, Some(false)));
        assert!(!announce_lagged(Some(true), false, None));
        assert!(!announce_lagged(None, false, Some(false)));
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
        assert!(shell_verdict(
            0x100, 0x100, "Progman", "Progman", false, false
        ));
        // Every strong shell surface, even when GetShellWindow reports another hwnd.
        for class in [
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
            "Shell_InputSwitchTopLevelWindow",
        ] {
            assert!(
                shell_verdict(0x100, 0x200, class, class, false, false),
                "{class} must be the shell"
            );
        }
        // Win11/UWP shell surfaces are shell only in the shell process.
        for class in [
            "Windows.UI.Core.CoreWindow",
            "ApplicationFrameWindow",
            "Windows.UI.Composition.DesktopWindowContentBridge",
        ] {
            assert!(
                shell_verdict(0x100, 0x300, class, class, true, false),
                "{class} owned by the shell process must be shell"
            );
            assert!(
                !shell_verdict(0x100, 0x300, class, class, false, false),
                "{class} in a real app must NOT be shell"
            );
        }
        // Shell-host processes (Start/Search/ShellHost/flyouts) are shell
        // even when explorer.exe is not their owner.
        assert!(shell_verdict(
            0x100,
            0x300,
            "Windows.UI.Core.CoreWindow",
            "",
            false,
            true
        ));
        // Taskbar-hosted child: its own class is generic, but its ROOT is
        // the taskbar (Win11 XAML islands / tray buttons).
        assert!(shell_verdict(
            0x100,
            0x300,
            "Windows.UI.Core.CoreWindow",
            "Shell_TrayWnd",
            false,
            false
        ));
        // Real text windows are NOT shell, even in explorer.exe.
        assert!(!shell_verdict(
            0x100, 0x400, "Edit", "Notepad", false, false
        ));
        assert!(!shell_verdict(
            0x100,
            0x500,
            "CabinetWClass",
            "CabinetWClass",
            true,
            false
        ));
        assert!(!shell_verdict(
            0x100,
            0x600,
            "CASCADIA_HOSTING_WINDOW_CLASS",
            "CASCADIA_HOSTING_WINDOW_CLASS",
            false,
            false
        ));
        // No shell window (logon/secure desktop): class evidence still works.
        assert!(shell_verdict(
            0,
            0x700,
            "Shell_TrayWnd",
            "Shell_TrayWnd",
            false,
            false
        ));
    }

    #[test]
    fn shell_host_processes_are_shell_but_real_apps_are_not() {
        for exe in [
            "StartMenuExperienceHost.exe",
            "SearchHost.exe",
            "ShellHost.exe",
            "ShellExperienceHost.exe",
            "TextInputHost.exe",
        ] {
            assert!(
                exe_is_shell_host(&format!(r"C:\Windows\SystemApps\x\{exe}")),
                "{exe} hosts shell UI"
            );
            // Case-insensitive, forward slashes too.
            assert!(exe_is_shell_host(&format!("/c/windows/{exe}")));
        }
        for exe in [
            r"C:\Windows\explorer.exe",
            r"C:\Program Files\Notepad++\notepad++.exe",
            r"C:\Program Files\Microsoft VS Code\Code.exe",
        ] {
            assert!(!exe_is_shell_host(exe), "{exe} is a real app");
        }
    }

    #[test]
    fn remembered_target_identity_rejects_recycled_hwnds() {
        // The happy path: same live window/thread/process/class, not shell.
        assert!(identity_ok(true, 100, 200, 100, 200, true, false));
        // HWND died.
        assert!(!identity_ok(false, 100, 200, 100, 200, true, false));
        // HWND recycled into another thread/process/class.
        assert!(!identity_ok(true, 101, 200, 100, 200, true, false));
        assert!(!identity_ok(true, 100, 201, 100, 200, true, false));
        assert!(!identity_ok(true, 100, 200, 100, 200, false, false));
        // The shell is never a target even if the handle matches.
        assert!(!identity_ok(true, 100, 200, 100, 200, true, true));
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
    fn input_state_source_never_contributes_the_shell() {
        // A text target, standing in for a remembered window handle.
        let target = TextTarget {
            hwnd: 0x1234,
            tid: 42,
            pid: 24,
            class: "Edit".into(),
        };
        let fg = Some(HWND(0x5678 as *mut _));
        // A validated remembered target wins even while the shell is
        // foreground (the tray-click case).
        assert_eq!(
            text_source(Some(&target), true, true, fg).map(|h| h.0 as isize),
            Some(0x1234)
        );
        // No valid target + shell foreground: the shell NEVER contributes.
        assert_eq!(text_source(None, false, true, fg), None);
        assert_eq!(text_source(Some(&target), false, true, fg), None);
        // No valid target + real foreground: the foreground is used.
        assert_eq!(
            text_source(None, false, false, fg).map(|h| h.0 as isize),
            Some(0x5678)
        );
        assert_eq!(
            text_source(Some(&target), false, false, fg).map(|h| h.0 as isize),
            Some(0x5678)
        );
        // Nothing foreground at all.
        assert_eq!(text_source(None, false, false, None), None);
    }

    #[test]
    fn activation_scope_targets_the_session_only() {
        use windows::Win32::UI::TextServices::{
            TF_IPPMF_DISABLEPROFILE, TF_IPPMF_DONTCARECURRENTINPUTLANGUAGE, TF_IPPMF_ENABLEPROFILE,
            TF_IPPMF_FORPROCESS, TF_IPPMF_FORSYSTEMALL,
        };
        // #51 item 2: the old test compared the constant with itself. Drive the
        // PROPERTIES the scope choice exists for instead: activate for the
        // session - FORPROCESS is narrower (one process), FORSYSTEMALL wider
        // (every session) - and no enable/disable/dontcare side bits, which
        // would change what ActivateProfile does rather than where. No
        // thread-scoped flag exists in the SDK, so there is nothing narrower to
        // exclude (see `switch_flags`' doc for why a scope-less flag would
        // target the CALLING host thread).
        let flags = switch_flags();
        assert_eq!(
            flags & TF_IPPMF_FORSESSION,
            TF_IPPMF_FORSESSION,
            "session scope must be set"
        );
        assert_eq!(
            flags & TF_IPPMF_FORPROCESS,
            0,
            "process scope is narrower than the session"
        );
        assert_eq!(
            flags & TF_IPPMF_FORSYSTEMALL,
            0,
            "system-wide is wider than the session"
        );
        assert_eq!(
            flags & (TF_IPPMF_ENABLEPROFILE | TF_IPPMF_DISABLEPROFILE),
            0,
            "no profile enable/disable side effect"
        );
        assert_eq!(
            flags & TF_IPPMF_DONTCARECURRENTINPUTLANGUAGE,
            0,
            "respect the current language"
        );
        // Drift pin: the exact value the switch has always used.
        assert_eq!(flags, TF_IPPMF_FORSESSION);
    }

    /// The refcount itself is not observable through COM, so this asserts the
    /// proxy in `crate::com`, not the count: a clean thread stays clean after
    /// two short-lived TSF managers. The old code called `CoInitializeEx` on
    /// every `profile_mgr()` and never `CoUninitialize`, so the second call
    /// left the count at 1 and the probe read S_FALSE.
    #[test]
    fn profile_mgr_twice_on_one_thread_leaves_the_apartment_refcount_at_baseline() {
        use crate::com::apartment_refcount_is_zero;
        assert!(
            apartment_refcount_is_zero(),
            "test thread must start without a COM apartment initialization"
        );
        drop(profile_mgr());
        drop(profile_mgr());
        assert!(
            apartment_refcount_is_zero(),
            "each profile_mgr() must balance its CoInitializeEx with CoUninitialize"
        );
    }
}

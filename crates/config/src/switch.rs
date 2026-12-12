//! System-input switching for the mode-switch hotkey: toggles the OS input
//! between the AvroKeyboard Bangla profile and whatever was active before it
//! (remembered on the way in; English-family fallback).
//!
//! Two-level activation: typing through the TIP activates it on the focused
//! thread, so switch-out must also post WM_INPUTLANGCHANGEREQUEST to the
//! foreground window — the session-default answer is not decisive.

use std::sync::Mutex;

use windows::core::{Result, GUID};
use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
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
    activate_profile(
        TF_PROFILETYPE_INPUTPROCESSOR,
        bangla_langid(),
        &CLSID_AVROKEYBOARD,
        &PROFILE_AVROKEYBOARD,
        HKL::default(),
    )
}

/// Activate an English-family keyboard layout for the whole session, and ask
/// the foreground window to switch its thread (see [`post_language_change`]).
fn activate_english() -> Result<()> {
    let Some((hkl, langid)) = english_layout() else {
        return Err(windows::core::Error::from_hresult(
            windows::core::HRESULT::from_win32(windows::Win32::Foundation::ERROR_NO_MORE_ITEMS.0),
        ));
    };
    // For a keyboard-layout profile, clsid/guidProfile must be GUID_NULL.
    let nil = GUID::zeroed();
    let res = activate_profile(TF_PROFILETYPE_KEYBOARDLAYOUT, langid, &nil, &nil, hkl);
    if res.is_ok() {
        post_language_change(hkl);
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
            // FORSESSION only: DONTCARECURRENTINPUTLANGUAGE leaves the
            // focused thread's input frozen (its documented meaning) — a
            // user-facing toggle must move the input.
            // (TF_IPPMF_FORSESSION = 0x20000000; an early draft used 0x2 and
            // both switch directions were dead.)
            TF_IPPMF_FORSESSION,
        )
    }
}

/// Ask the foreground window AND its focus window to switch thread input to
/// `hkl` (`WM_INPUTLANGCHANGEREQUEST`): TSF-managed top-level frames can
/// swallow the legacy message — only a proc chain reaching `DefWindowProc`
/// (typically the focused edit) acts on it; posts to a higher-IL foreground
/// are UIPI-dropped silently. The caller's outcome check is the honest
/// signal (per-thread activation makes the session answer non-decisive).
fn post_language_change(hkl: HKL) {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId, PostMessageW,
        GUITHREADINFO, WM_INPUTLANGCHANGEREQUEST,
    };
    // SAFETY: Win32 call with local in/out buffers and handles owned by this window/object; failures checked or explicitly ignored by design.
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_invalid() {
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

/// Badge truth: the foreground HKL is the only reliable signal — the session
/// default can disagree with the live input (§two-level-activation) and the
/// global `ModeOpen` DWORD reflects whichever host published last. Bangla =
/// LANG_BENGALI low byte 0x45 (the Avro TIP and its base Bengali layout).
pub fn foreground_is_bangla() -> Option<bool> {
    foreground_hkl().map(|(_, langid, _)| (langid & 0xFF) == 0x45)
}

/// Compact one-line profile dump for the probe log (`avro_config.log`).
fn fmt_profile(p: &TF_INPUTPROCESSORPROFILE) -> String {
    format!(
        "type={} langid=0x{:04X} clsid={:?} profile={:?} hkl=0x{:X} flags=0x{:X}",
        p.dwProfileType, p.langid, p.clsid, p.guidProfile, p.hkl.0 as usize, p.dwFlags
    )
}

/// Post a Bangla HKL from the system layout list to the foreground window —
/// the window-level counterpart of `switch_back`'s post. Needed because a
/// repeated `ActivateProfile` is a thread-level no-op when TSF still records
/// the TIP as that thread's input while the window's HKL sits on English.
fn post_bangla_change() -> bool {
    post_change_matching(|hkl_low| hkl_low & 0xFF == 0x45, "post_bangla_change")
}

/// Switch-out escalation: try every loaded English-family HKL — the
/// first-listed one is not always the form a TSF window accepts.
fn post_english_change() -> bool {
    post_change_matching(english_langid, "post_english_change")
}

/// HKL enumerator shared by both escalations: post every layout matching
/// `keep` (raw low byte for Bangla, English langid for English).
// SAFETY: GetKeyboardLayoutList/PostMessage with local buffers and HKL handle VALUES (never dereferenced).
fn post_change_matching(keep: impl Fn(u16) -> bool, tag: &str) -> bool {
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
                post_language_change(*hkl);
                posted_any = true;
            }
        }
        posted_any
    }
}

/// Toggle the *system* input between AvroKeyboard Bangla and whatever was
/// active before Avro (remembered on the way in; English fallback). Safe
/// from any thread (initializes its own COM apartment). Returns a status
/// line describing the new input.
pub fn toggle() -> String {
    toggle_status().text
}

/// [`toggle`] with the explicit outcome polarity the tray needs: `ok` is
/// false whenever the switch did not actually take (activation error, or
/// the foreground window kept its own input), so a silent failure can be
/// reported instead of leaving the tray dead.
///
/// FORSESSION activation can lag on the focused thread, so after the first
/// shot the foreground HKL is the judge: up to 3 retries, 120 ms apart,
/// re-activating until the input actually moved (which also makes the tray
/// badge instant).
pub fn toggle_status() -> SwitchStatus {
    toggle_status_impl(true)
}

/// [`toggle_status`] for a session-level switch (tray click / tray menu):
/// the foreground is the shell or the host's own hidden message window, not
/// the window the user will type in, so there is no window HKL to judge and
/// no per-window retry to run. Direction comes from the active profile and
/// the activation result is the verdict.
pub fn toggle_status_session() -> SwitchStatus {
    toggle_status_impl(false)
}

fn toggle_status_impl(judge_window: bool) -> SwitchStatus {
    // Direction MUST come from the foreground HKL: the session default can
    // disagree with the live input (§two-level-activation). The session
    // answer is only the fallback when no foreground truth exists.
    let fg_bangla = if judge_window {
        crate::switch::foreground_is_bangla()
    } else {
        None
    };
    let switching_to_bangla = match fg_bangla {
        Some(bangla) => !bangla,
        None => !matches!(active_profile(), Some(p) if is_avro(&p)),
    };
    crate::probe(&format!(
        "toggle: switching_to_bangla={switching_to_bangla} fg={fg_bangla:?} current={}",
        active_profile()
            .as_ref()
            .map(fmt_profile)
            .unwrap_or_else(|| "unavailable".into())
    ));
    let mut status = if switching_to_bangla {
        switch_to_bangla_l(crate::lang::Lang::En)
    } else {
        switch_back_status()
    };
    // The achieved target, not the requested direction: switching back can
    // land on a remembered BENGALI layout, where flipping the requested
    // direction would misjudge a successful switch as ignored and re-post
    // English. `switch_back_status` reports what it actually aimed at.
    let mut want = status.target_bangla;
    if judge_window {
        for _ in 0..3 {
            std::thread::sleep(std::time::Duration::from_millis(120));
            match (want, crate::switch::foreground_is_bangla()) {
                (_, None) => break, // no foreground truth — accept the session answer
                (true, Some(true)) | (false, Some(false)) => break,
                (true, Some(false)) | (false, Some(true)) => {
                    crate::probe("toggle: propagation lag — re-activating");
                    if want {
                        // Session already ours but window HKL still English —
                        // re-activation alone is a no-op; post the switch instead.
                        let _ = post_bangla_change();
                    } else {
                        // Symmetric escalation: re-activation alone cannot move a
                        // TSF-managed window — post every English HKL instead.
                        let _ = post_english_change();
                    }
                    status = if want {
                        switch_to_bangla_l(crate::lang::Lang::En)
                    } else {
                        switch_back_status()
                    };
                    want = status.target_bangla;
                }
            }
        }
    }
    // Honest status: match the OBSERVED foreground truth, never the session
    // answer — a TSF-managed window can swallow the switch-out.
    let observed = if judge_window {
        crate::switch::foreground_is_bangla()
    } else {
        None
    };
    if matches!(observed, Some(bangla) if bangla != want) {
        crate::probe("toggle: switch did not take effect on this window");
    }
    toggle_verdict(observed, want, status)
}

/// Final toggle verdict: a readable foreground HKL that still disagrees with
/// the target means the window swallowed the switch, even when the session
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
fn switch_back_status() -> SwitchStatus {
    let remembered = *REMEMBERED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(r) = remembered {
        let p = r.restore();
        crate::probe(&format!("switch_back: restoring {}", fmt_profile(&p)));
        let res = if p.dwProfileType == TF_PROFILETYPE_KEYBOARDLAYOUT {
            // For a keyboard-layout profile clsid/guidProfile must be
            // GUID_NULL; the HKL carries the identity.
            let nil = GUID::zeroed();
            let r = activate_profile(p.dwProfileType, p.langid, &nil, &nil, p.hkl);
            if r.is_ok() {
                post_language_change(p.hkl);
            }
            r
        } else {
            activate_profile(
                p.dwProfileType,
                p.langid,
                &p.clsid,
                &p.guidProfile,
                HKL::default(),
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
    switch_to_english_l(crate::lang::Lang::En)
}

/// Activate the AvroKeyboard Bangla TIP directly (the settings buttons'
/// path; same mechanism as `toggle`) and remember the input being left for
/// a later toggle-back. A failed current-input query clears the memory —
/// an unknown "previous" beats restoring a stale one. Returns a GUI status
/// line.
pub fn switch_to_bangla() -> String {
    match active_profile() {
        Some(p) if !is_avro(&p) => {
            *REMEMBERED.lock().unwrap_or_else(|e| e.into_inner()) =
                Some(RememberedInput::snapshot(&p));
        }
        Some(_) => {} // already Avro — keep the existing memory
        None => *REMEMBERED.lock().unwrap_or_else(|e| e.into_inner()) = None,
    }
    let status = match activate_bangla() {
        Ok(()) => "Now using Avro Bangla".into(),
        Err(e) => format!("Switch failed. {e}"),
    };
    crate::probe(&format!("switch_to_bangla: {status}"));
    status
}

/// Activate an English keyboard layout directly. Returns a status line for
/// the GUI.
pub fn switch_to_english() -> String {
    let status = match activate_english() {
        Ok(()) => "Now using English".into(),
        Err(e) => format!("Switch failed. {e}"),
    };
    crate::probe(&format!("switch_to_english: {status}"));
    status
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
}

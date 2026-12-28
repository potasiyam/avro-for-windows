//! Input-change wake-up sinks: every callback just posts `WM_APP_BADGE` and
//! derives nothing (never touches host state — it can fire re-entrantly
//! inside our own `ActivateProfile`). Channel notes: the DLL announces
//! activation truth by posting — no public API reports another thread's
//! active TIP.

use avro_keyboard_config::probe;
use windows::core::{implement, Interface, GUID};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Input::KeyboardAndMouse::HKL;
use windows::Win32::UI::TextServices::{
    CLSID_TF_InputProcessorProfiles, CLSID_TF_ThreadMgr, ITfInputProcessorProfileActivationSink,
    ITfInputProcessorProfileActivationSink_Impl, ITfInputProcessorProfiles,
    ITfLanguageProfileNotifySink, ITfLanguageProfileNotifySink_Impl, ITfSource, ITfThreadMgr,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::WM_APP_BADGE;

/// Post a badge wake. `src` rides WPARAM so the handler's trace line can
/// attribute each flip: 0 = foreground hook, 1 = activation sink, 2 =
/// language-profile sink.
fn wake(hwnd: usize, src: usize) {
    // SAFETY: Win32 call with local in/out buffers and handles owned by this window/object; failures checked or explicitly ignored by design.
    unsafe {
        let _ = PostMessageW(
            Some(HWND(hwnd as *mut _)),
            WM_APP_BADGE,
            WPARAM(src),
            LPARAM(0),
        );
    }
}

/// The advised sinks plus everything keeping the connections alive.
pub(crate) struct ActivationSink {
    /// Keeps the per-thread manager (and thus the advice) alive.
    _thread_mgr: Option<ITfThreadMgr>,
    /// The session profiles object both global sinks hang off.
    _profiles: ITfInputProcessorProfiles,
    prof_source: ITfSource,
    tm_source: Option<ITfSource>,
    cookie_lang: Option<u32>,
    cookie_act_profiles: Option<u32>,
    cookie_act_tm: Option<u32>,
}

impl ActivationSink {
    /// Advise on the calling (STA) thread — the message loop pumps, so
    /// cross-apartment deliveries are dispatched. `None` = no channel — the
    /// badge keeps working via the foreground hook and the host's own
    /// toggles (the pre-sink behavior).
    pub(crate) fn advise(hwnd: usize) -> Option<Self> {
        // SAFETY: apartment initialization for COM use on the host UI thread;
        // intentionally unpaired — advise() runs once at startup and the
        // apartment lives for the process lifetime (tabtip.rs precedent).
        unsafe {
            let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            if hr.is_err() {
                probe(&format!(
                    "activation sink: CoInitializeEx failed 0x{:08X}",
                    hr.0
                ));
                return None;
            }
            let profiles: ITfInputProcessorProfiles = match CoCreateInstance(
                &CLSID_TF_InputProcessorProfiles,
                None,
                CLSCTX_INPROC_SERVER,
            ) {
                Ok(p) => p,
                Err(e) => {
                    probe(&format!(
                        "activation sink: profiles CoCreateInstance failed: {e}"
                    ));
                    return None;
                }
            };
            let Ok(prof_source) = profiles.cast::<ITfSource>() else {
                probe("activation sink: profiles ITfSource QI failed");
                return None;
            };
            let act_sink: ITfInputProcessorProfileActivationSink = Sink { hwnd }.into();
            let lang_sink: ITfLanguageProfileNotifySink = LangSink { hwnd }.into();

            // Global channels on the profiles object.
            let cookie_lang =
                match prof_source.AdviseSink(&ITfLanguageProfileNotifySink::IID, &lang_sink) {
                    Ok(c) => {
                        probe("lang profile sink: advised (global language broadcast)");
                        Some(c)
                    }
                    Err(e) => {
                        probe(&format!("lang profile sink: AdviseSink failed: {e}"));
                        None
                    }
                };
            let cookie_act_profiles = match prof_source
                .AdviseSink(&ITfInputProcessorProfileActivationSink::IID, &act_sink)
            {
                Ok(c) => {
                    probe("activation sink: advised on profiles object");
                    Some(c)
                }
                Err(e) => {
                    probe(&format!("activation sink: profiles AdviseSink failed: {e}"));
                    None
                }
            };

            // Per-thread manager for in-thread deliveries (our own toggles).
            // Joined via Activate — an unactivated thread mgr participates in
            // nothing. Kept even though it never saw external switches: the
            // in-flight Ctrl+F12 path is exactly in-thread.
            let thread_mgr: ITfThreadMgr =
                match CoCreateInstance(&CLSID_TF_ThreadMgr, None, CLSCTX_INPROC_SERVER) {
                    Ok(t) => t,
                    Err(e) => {
                        probe(&format!("activation sink: CoCreateInstance failed: {e}"));
                        return None;
                    }
                };
            match thread_mgr.Activate() {
                Ok(client) => probe(&format!(
                    "activation sink: thread mgr activated, client={client}"
                )),
                Err(e) => probe(&format!(
                    "activation sink: ThreadMgr Activate failed: {e} — continuing"
                )),
            }
            let (tm_source, cookie_act_tm) = match thread_mgr.cast::<ITfSource>() {
                Ok(src) => {
                    match src.AdviseSink(&ITfInputProcessorProfileActivationSink::IID, &act_sink) {
                        Ok(c) => {
                            probe("activation sink: advised on thread mgr (in-thread)");
                            (Some(src), Some(c))
                        }
                        Err(e) => {
                            probe(&format!(
                                "activation sink: thread-mgr AdviseSink failed: {e}"
                            ));
                            (Some(src), None)
                        }
                    }
                }
                Err(e) => {
                    probe(&format!(
                        "activation sink: thread-mgr ITfSource QI failed: {e}"
                    ));
                    (None, None)
                }
            };

            if cookie_lang.is_none() && cookie_act_profiles.is_none() && cookie_act_tm.is_none() {
                probe("activation sink: no channel advised — badge falls back to fg-hook");
                return None;
            }
            Some(Self {
                _thread_mgr: Some(thread_mgr),
                _profiles: profiles,
                prof_source,
                tm_source,
                cookie_lang,
                cookie_act_profiles,
                cookie_act_tm,
            })
        }
    }

    pub(crate) fn unadvise(&mut self) {
        // SAFETY: unadvise/remove with the cookie or handle returned by the matching Advise/Add earlier in this object's lifetime.
        unsafe {
            if let Some(c) = self.cookie_act_profiles.take() {
                if let Err(e) = self.prof_source.UnadviseSink(c) {
                    probe(&format!(
                        "activation sink: profiles UnadviseSink failed: {e}"
                    ));
                }
            }
            if let Some(c) = self.cookie_lang.take() {
                if let Err(e) = self.prof_source.UnadviseSink(c) {
                    probe(&format!("lang profile sink: UnadviseSink failed: {e}"));
                }
            }
            if let Some(src) = self.tm_source.take() {
                if let Some(c) = self.cookie_act_tm.take() {
                    if let Err(e) = src.UnadviseSink(c) {
                        probe(&format!(
                            "activation sink: thread-mgr UnadviseSink failed: {e}"
                        ));
                    }
                }
            }
            probe("activation sink: unadvised");
        }
    }
}

#[implement(ITfInputProcessorProfileActivationSink)]
struct Sink {
    hwnd: usize,
}

impl ITfInputProcessorProfileActivationSink_Impl for Sink_Impl {
    fn OnActivated(
        &self,
        _dwprofiletype: u32,
        _langid: u16,
        _clsid: *const GUID,
        _catid: *const GUID,
        _guidprofile: *const GUID,
        _hkl: HKL,
        _dwflags: u32,
    ) -> windows::core::Result<()> {
        wake(self.hwnd, 1);
        Ok(())
    }
}

#[implement(ITfLanguageProfileNotifySink)]
struct LangSink {
    hwnd: usize,
}

impl ITfLanguageProfileNotifySink_Impl for LangSink_Impl {
    fn OnLanguageChange(&self, _langid: u16) -> windows::core::Result<windows::core::BOOL> {
        Ok(windows::core::BOOL(1)) // accept every pending language change
    }
    fn OnLanguageChanged(&self) -> windows::core::Result<()> {
        wake(self.hwnd, 2);
        Ok(())
    }
}

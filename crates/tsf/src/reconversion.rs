//! Shell reconversion lane: `ITfFnReconversion` served through the existing
//! `ITfFunctionProvider::GetFunction` path (#176). The per-service ring of
//! committed roman sources (see `service::reconversion_ring`) is captured at
//! the single commit choke point; this object only reads it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use windows::core::{implement, ComObjectInner, Error, OutRef, Ref, Result, BOOL, BSTR};
use windows::Win32::Foundation::{E_FAIL, E_INVALIDARG, E_POINTER};
use windows::Win32::UI::TextServices::{
    ITfCandidateList, ITfEditSession, ITfFnReconversion, ITfFnReconversion_Impl, ITfFunction_Impl,
    ITfRange, ITfTextInputProcessorEx, TF_ES_READ, TF_ES_SYNC,
};

use crate::service::TextService_Impl;

/// Bounded UTF-16 read of a shell-supplied range: a longer range cannot match
/// a one-word commit and is refused, and no unbounded allocation happens in a
/// COM callback. Shared with the in-session TOCTOU re-verify
/// (edit_session.rs #197) so both reads use one bound.
pub(crate) const MAX_RANGE_TEXT_UNITS: usize = 256;

/// The exact text covered by `range`. `None` means the shell gave us something
/// we cannot read — treated as a mismatch (fail closed, never replace text we
/// have not verified). `ITfRange::GetText` needs a real edit cookie (`ec=0`
/// fails with `TF_E_NOLOCK`), so the primary read is a synchronous read-only
/// edit session; the cookie-less read is only a fallback for shells whose
/// ranges cannot open a session.
fn range_text(svc: &TextService_Impl, range: &ITfRange) -> Option<String> {
    // SAFETY: `GetContext` is a pure interface query; the returned context is
    // used only for a read-only sync session, never held across a RefCell
    // borrow. Fall back to the last focused context as the Reconvert arm does.
    let ctx = unsafe { range.GetContext().ok() }.or_else(|| svc.last_context());
    if let Some(ctx) = ctx {
        let text = Rc::new(RefCell::new(None));
        let ran = Rc::new(Cell::new(false));
        let session: ITfEditSession =
            crate::edit_session::RangeTextSession::new(range.clone(), text.clone(), ran.clone())
                .into_object()
                .into_interface();
        // SAFETY: read-only sync request on a live context with the real
        // TfClientId; the shared cells are not borrowed across the COM call.
        let _ =
            unsafe { ctx.RequestEditSession(svc.client_id(), &session, TF_ES_READ | TF_ES_SYNC) };
        if ran.get() {
            if let Some(text) = text.borrow().clone() {
                return Some(text);
            }
        }
    }
    let mut buf = [0u16; MAX_RANGE_TEXT_UNITS];
    let mut cch = 0u32;
    // SAFETY: the stack buffer outlives the call, the out-length is a local,
    // and the range ref is pinned by the caller for the duration.
    unsafe { range.GetText(0, 0, &mut buf, &mut cch).ok()? };
    Some(String::from_utf16_lossy(
        &buf[..(cch as usize).min(buf.len())],
    ))
}

/// Refuse a range that is not the committed word: `S_OK` + NULL out-range +
/// `fConvertable=0` is the documented "this range isn't convertible" shape.
unsafe fn refuse(ppnewrange: OutRef<'_, ITfRange>, pfconvertable: *mut BOOL) -> Result<()> {
    *pfconvertable = BOOL(0);
    if !ppnewrange.is_null() {
        ppnewrange.write(None)?;
    }
    Ok(())
}

/// The function object returned by `ITfFunctionProvider::GetFunction` for
/// `IID_ITfFnReconversion`. `svc` is valid while `keep_alive` holds the
/// service's COM identity (no cycles: the service never holds this object).
#[implement(ITfFnReconversion)]
pub(crate) struct Reconversion {
    svc: *const TextService_Impl,
    #[allow(dead_code)]
    keep_alive: ITfTextInputProcessorEx,
}

impl Reconversion {
    pub(crate) fn interface(
        svc: *const TextService_Impl,
        keep_alive: ITfTextInputProcessorEx,
    ) -> ITfFnReconversion {
        Self { svc, keep_alive }.into_object().to_interface()
    }
}

impl ITfFunction_Impl for Reconversion_Impl {
    fn GetDisplayName(&self) -> Result<BSTR> {
        Ok(BSTR::from("Avro Keyboard Reconversion"))
    }
}

impl ITfFnReconversion_Impl for Reconversion_Impl {
    fn QueryRange(
        &self,
        prange: Ref<windows::Win32::UI::TextServices::ITfRange>,
        ppnewrange: OutRef<windows::Win32::UI::TextServices::ITfRange>,
        pfconvertable: *mut BOOL,
    ) -> Result<()> {
        // SAFETY: caller-supplied out-pointer, null-checked before writing (COM contract).
        if pfconvertable.is_null() {
            return Err(Error::from(E_POINTER));
        }
        unsafe { *pfconvertable = BOOL(0) };
        if prange.is_null() {
            return Err(Error::from(E_INVALIDARG));
        }
        // SAFETY: `svc` is pinned by this object's keep_alive interface ref; COM invokes us only on the service's apartment thread. The ring borrow is dropped before any COM/out-pointer write.
        let svc = unsafe { &*self.svc };
        let entry = { svc.reconversion_ring.borrow().back().cloned() };
        let Some(entry) = entry else {
            // No committed word: never fabricate a range we cannot convert.
            return Err(Error::from(E_FAIL));
        };
        // The contract is about the text pRange COVERS, not the ring's
        // existence: a selection over an older or user-edited word must not be
        // reported convertible (Reconvert would replace it with this word).
        let Some(text) = prange.as_ref().and_then(|r| range_text(svc, r)) else {
            return unsafe { refuse(ppnewrange, pfconvertable) };
        };
        if text != entry.output {
            crate::alog!("reconversion: QueryRange range text mismatch -> refuse");
            return unsafe { refuse(ppnewrange, pfconvertable) };
        }
        // One-word design: the caller's range IS the convertible range; no
        // per-character map is kept, so forward it unchanged.
        ppnewrange.write(prange.cloned())?;
        unsafe { *pfconvertable = BOOL(1) };
        Ok(())
    }

    /// Serves the commit-time candidates retained in the reconversion ring
    /// without verifying the range text: this path is display-only, so the
    /// worst case is a wrong-word candidate popup, never wrong document text.
    /// A guard here would need another synchronous range read on every probe;
    /// `Reconvert` is the guarded path that verifies before replacing text.
    fn GetReconversion(
        &self,
        _prange: Ref<windows::Win32::UI::TextServices::ITfRange>,
    ) -> Result<ITfCandidateList> {
        // SAFETY: see QueryRange — service pinned for this object's lifetime.
        let svc = unsafe { &*self.svc };
        let entry = { svc.reconversion_ring.borrow().back().cloned() };
        let Some(entry) = entry else {
            return Err(Error::from(E_FAIL));
        };
        // The exact commit-time list is snapshotted at the commit choke point
        // (#191 finding 2). Rebuilding here with `Engine::new(options)` would
        // drop the live DB/autocorrect and diverge for DICT-mode words and
        // autocorrected typos; it would also read the live engine's Predicting
        // state. No borrow of the ring spans this call.
        let items = entry.candidates;
        crate::alog!(
            "reconversion: GetReconversion len={} -> {} candidates",
            entry.source.chars().count(),
            items.len()
        );
        Ok(crate::search_provider::CandidateList::interface(items))
    }

    fn Reconvert(&self, prange: Ref<windows::Win32::UI::TextServices::ITfRange>) -> Result<()> {
        // SAFETY: see QueryRange — service pinned for this object's lifetime.
        let svc = unsafe { &*self.svc };
        let entry = { svc.reconversion_ring.borrow().back().cloned() };
        let Some(entry) = entry else {
            return Err(Error::from(E_FAIL));
        };
        // Defence in depth: a host may call Reconvert without QueryRange. Never
        // overwrite text that is not the word we committed. This read is a
        // SEPARATE read-only session — the queued write session re-verifies
        // under its own granted cookie (#197 TOCTOU close).
        let Some(text) = prange.as_ref().and_then(|r| range_text(svc, r)) else {
            return Err(Error::from(E_FAIL));
        };
        if text != entry.output {
            crate::alog!("reconversion: Reconvert range text mismatch -> refuse");
            return Err(Error::from(E_FAIL));
        }
        // The live engine is NOT seeded here: it advances only inside
        // DoEditSession, so a refused/queued session never leaves a dangling
        // buffer with no composition.
        let ctx = prange
            .as_ref()
            .and_then(|r| unsafe { r.GetContext().ok() })
            .or_else(|| svc.last_context());
        let range = prange.cloned();
        match ctx {
            Some(ctx) => {
                let _ = svc.request(
                    &ctx,
                    crate::edit_session::SessionAction::Reconvert {
                        source: entry.source,
                        options: entry.options,
                        // Retained commit output — the session's in-cookie
                        // re-verify compares the range text against this
                        // before seeding/writing (#197).
                        expected: entry.output,
                        range,
                    },
                );
                crate::alog!("reconversion: Reconvert session requested");
            }
            None => {
                crate::alog!("reconversion: Reconvert has no context; composition not reopened")
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use windows::core::{implement, ComObjectInner, Interface, PWSTR};

    use avro_keyboard_parser::{Autocorrect, EngineOptions};
    use windows::core::{Error, GUID};
    use windows::Win32::Foundation::{E_FAIL, E_NOTIMPL};
    use windows::Win32::System::Com::IDataObject;
    use windows::Win32::UI::TextServices::{
        ITfContext, ITfEditSession, ITfFnReconversion, ITfFunction, ITfFunctionProvider, ITfRange,
        ITfRange_Impl, ITfTextInputProcessorEx, TfAnchor, TfGravity, TfShiftDir, TF_HALTCOND,
    };

    use super::super::service::{CommitSource, TextService};

    #[implement(ITfRange)]
    struct TestRange {
        text: RefCell<String>,
    }

    #[allow(clippy::too_many_arguments)]
    impl ITfRange_Impl for TestRange_Impl {
        fn GetText(
            &self,
            _ec: u32,
            _dwflags: u32,
            pchtext: PWSTR,
            cchmax: u32,
            pcch: *mut u32,
        ) -> windows::core::Result<()> {
            let units: Vec<u16> = self.text.borrow().encode_utf16().collect();
            let n = (units.len() as u32).min(cchmax.saturating_sub(1)) as usize;
            // SAFETY: fake range backed by our own Vec; n <= cchmax - 1 and the
            // caller's buffer is valid for that many UTF-16 units.
            unsafe {
                if !pchtext.is_null() && n > 0 {
                    std::ptr::copy_nonoverlapping(units.as_ptr(), pchtext.0, n);
                }
                if !pcch.is_null() {
                    *pcch = n as u32;
                }
            }
            Ok(())
        }
        fn SetText(
            &self,
            _ec: u32,
            _dwflags: u32,
            _pchtext: &windows::core::PCWSTR,
            _cch: i32,
        ) -> windows::core::Result<()> {
            Err(Error::from(E_NOTIMPL))
        }
        fn GetFormattedText(&self, _ec: u32) -> windows::core::Result<IDataObject> {
            Err(Error::from(E_NOTIMPL))
        }
        fn GetEmbedded(
            &self,
            _ec: u32,
            _rguidservice: *const GUID,
            _riid: *const GUID,
        ) -> windows::core::Result<windows::core::IUnknown> {
            Err(Error::from(E_NOTIMPL))
        }
        fn InsertEmbedded(
            &self,
            _ec: u32,
            _dwflags: u32,
            _pdataobject: windows::core::Ref<IDataObject>,
        ) -> windows::core::Result<()> {
            Err(Error::from(E_NOTIMPL))
        }
        fn ShiftStart(
            &self,
            _ec: u32,
            _cchreq: i32,
            _pcch: *mut i32,
            _phalt: *const TF_HALTCOND,
        ) -> windows::core::Result<()> {
            Err(Error::from(E_NOTIMPL))
        }
        fn ShiftEnd(
            &self,
            _ec: u32,
            _cchreq: i32,
            _pcch: *mut i32,
            _phalt: *const TF_HALTCOND,
        ) -> windows::core::Result<()> {
            Err(Error::from(E_NOTIMPL))
        }
        fn ShiftStartToRange(
            &self,
            _ec: u32,
            _prange: windows::core::Ref<ITfRange>,
            _apos: TfAnchor,
        ) -> windows::core::Result<()> {
            Err(Error::from(E_NOTIMPL))
        }
        fn ShiftEndToRange(
            &self,
            _ec: u32,
            _prange: windows::core::Ref<ITfRange>,
            _apos: TfAnchor,
        ) -> windows::core::Result<()> {
            Err(Error::from(E_NOTIMPL))
        }
        fn ShiftStartRegion(
            &self,
            _ec: u32,
            _dir: TfShiftDir,
        ) -> windows::core::Result<windows::core::BOOL> {
            Err(Error::from(E_NOTIMPL))
        }
        fn ShiftEndRegion(
            &self,
            _ec: u32,
            _dir: TfShiftDir,
        ) -> windows::core::Result<windows::core::BOOL> {
            Err(Error::from(E_NOTIMPL))
        }
        fn IsEmpty(&self, _ec: u32) -> windows::core::Result<windows::core::BOOL> {
            Err(Error::from(E_NOTIMPL))
        }
        fn Collapse(&self, _ec: u32, _apos: TfAnchor) -> windows::core::Result<()> {
            Err(Error::from(E_NOTIMPL))
        }
        fn IsEqualStart(
            &self,
            _ec: u32,
            _pwith: windows::core::Ref<ITfRange>,
            _apos: TfAnchor,
        ) -> windows::core::Result<windows::core::BOOL> {
            Err(Error::from(E_NOTIMPL))
        }
        fn IsEqualEnd(
            &self,
            _ec: u32,
            _pwith: windows::core::Ref<ITfRange>,
            _apos: TfAnchor,
        ) -> windows::core::Result<windows::core::BOOL> {
            Err(Error::from(E_NOTIMPL))
        }
        fn CompareStart(
            &self,
            _ec: u32,
            _pwith: windows::core::Ref<ITfRange>,
            _apos: TfAnchor,
        ) -> windows::core::Result<i32> {
            Err(Error::from(E_NOTIMPL))
        }
        fn CompareEnd(
            &self,
            _ec: u32,
            _pwith: windows::core::Ref<ITfRange>,
            _apos: TfAnchor,
        ) -> windows::core::Result<i32> {
            Err(Error::from(E_NOTIMPL))
        }
        fn AdjustForInsert(
            &self,
            _ec: u32,
            _cchinsert: u32,
        ) -> windows::core::Result<windows::core::BOOL> {
            Err(Error::from(E_NOTIMPL))
        }
        fn GetGravity(
            &self,
            _pgstart: *mut TfGravity,
            _pgend: *mut TfGravity,
        ) -> windows::core::Result<()> {
            Err(Error::from(E_NOTIMPL))
        }
        fn SetGravity(
            &self,
            _ec: u32,
            _gstart: TfGravity,
            _gend: TfGravity,
        ) -> windows::core::Result<()> {
            Err(Error::from(E_NOTIMPL))
        }
        fn Clone(&self) -> windows::core::Result<ITfRange> {
            Ok(TestRange {
                text: RefCell::new(self.text.borrow().clone()),
            }
            .into_object()
            .to_interface())
        }
        fn GetContext(&self) -> windows::core::Result<ITfContext> {
            Err(Error::from(E_NOTIMPL))
        }
    }

    fn test_range(text: &str) -> ITfRange {
        TestRange {
            text: RefCell::new(text.to_string()),
        }
        .into_object()
        .to_interface()
    }

    fn commit_source(source: &str, output: &str) -> CommitSource {
        CommitSource {
            source: source.to_string(),
            options: EngineOptions::default(),
            output: output.to_string(),
            candidates: vec![output.to_string()],
        }
    }

    fn service() -> windows::core::ComObject<TextService> {
        TextService::with_autocorrect(Autocorrect::empty()).into_object()
    }

    fn reconversion(svc: &windows::core::ComObject<TextService>) -> ITfFnReconversion {
        let iface: ITfTextInputProcessorEx = svc.to_interface();
        let provider: ITfFunctionProvider = iface.cast().expect("QI for ITfFunctionProvider");
        let unknown = unsafe {
            provider
                .GetFunction(&GUID::zeroed(), &ITfFnReconversion::IID)
                .expect("GetFunction(ITfFnReconversion)")
        };
        unknown.cast().expect("QI for ITfFnReconversion")
    }

    #[test]
    fn query_range_reports_convertable_and_forwards_range() {
        let svc = service();
        svc.record_commit_source(commit_source("ami", "আমি"));
        let reconv = reconversion(&svc);
        let range = test_range("আমি");
        unsafe {
            let mut out: Option<ITfRange> = None;
            let mut convertable = windows::core::BOOL(0);
            reconv
                .QueryRange(&range, &mut out, &mut convertable)
                .unwrap();
            assert_eq!(convertable, windows::core::BOOL(1));
            assert!(out.is_some(), "the committed-word range must be returned");
        }
    }

    #[test]
    fn range_text_session_reads_under_a_real_edit_cookie() {
        let range = test_range("আমি");
        let text = Rc::new(RefCell::new(None));
        let ran = Rc::new(Cell::new(false));
        let session: ITfEditSession =
            crate::edit_session::RangeTextSession::new(range, text.clone(), ran.clone())
                .into_object()
                .into_interface();
        // SAFETY: fake in-crate host granting a synchronous edit cookie (7).
        unsafe { session.DoEditSession(7).unwrap() };
        assert!(ran.get());
        assert_eq!(text.borrow().as_deref(), Some("আমি"));
    }

    /// #197: the in-cookie read the write session's re-verify uses — same
    /// GetText shape as RangeTextSession, minus the wrapping session (the
    /// caller is already inside one). Pins the read against the text-backed
    /// fake range under a granted cookie value.
    #[test]
    fn range_text_under_cookie_reads_the_live_range_text() {
        let range = test_range("আমি");
        assert_eq!(
            crate::edit_session::range_text_under_cookie(7, &range).as_deref(),
            Some("আমি")
        );
        // The TOCTOU flip is observable through the SAME read: the host
        // changed the selection; the re-verify must see the new text.
        let flipped = test_range("পুরনো");
        assert_eq!(
            crate::edit_session::range_text_under_cookie(7, &flipped).as_deref(),
            Some("পুরনো")
        );
    }

    /// The key #191 regression: a host selecting an older/user-edited word
    /// must get "not convertable", not the last committed word's Bangla
    /// pasted over the selection.
    #[test]
    fn query_range_refuses_a_selection_over_different_text() {
        let svc = service();
        svc.record_commit_source(commit_source("ami", "আমি"));
        let reconv = reconversion(&svc);
        let range = test_range("পুরনো");
        unsafe {
            let mut out: Option<ITfRange> = Some(test_range("sentinel"));
            let mut convertable = windows::core::BOOL(1);
            reconv
                .QueryRange(&range, &mut out, &mut convertable)
                .unwrap();
            assert_eq!(convertable, windows::core::BOOL(0));
            assert!(out.is_none(), "ppNewRange must be NULL on refusal");
            assert_eq!(reconv.Reconvert(&range).unwrap_err().code(), E_FAIL);
        }
        assert_eq!(
            svc.engine.borrow().buffer(),
            "",
            "a refused reconversion must not seed the engine"
        );
    }

    #[test]
    fn commit_capture_records_the_output_that_landed() {
        let svc = service();
        svc.engine.borrow_mut().translate_seq("ami");
        let (expected_options, expected_candidates) = {
            let engine = svc.engine.borrow();
            (engine.options.clone(), engine.last_candidates().to_vec())
        };
        let entry = svc
            .capture_commit_source()
            .expect("an in-flight word must be captured");
        assert_eq!(entry.source, "ami");
        assert_eq!(entry.output, "আমি");
        assert_eq!(entry.options, expected_options);
        assert_eq!(entry.candidates, expected_candidates);
        svc.record_commit_source(entry);
        assert_eq!(svc.reconversion_ring.borrow().back().unwrap().output, "আমি");
    }

    #[test]
    fn get_reconversion_returns_the_commit_time_candidate_snapshot() {
        let svc = service();
        let mut entry = commit_source("ami", "আমি");
        // A DICT/autocorrect-only row the throwaway `Engine::new` could never
        // rebuild: GetReconversion must serve the snapshot verbatim.
        entry.candidates = vec!["আমি".to_string(), "dict-only".to_string()];
        svc.record_commit_source(entry);
        let reconv = reconversion(&svc);
        let range = test_range("আমি");
        unsafe {
            let f: ITfFunction = reconv.cast().expect("ITfFunction base must QI");
            assert_eq!(f.GetDisplayName().unwrap(), "Avro Keyboard Reconversion");
            let list = reconv.GetReconversion(&range).unwrap();
            let n = list.GetCandidateNum().unwrap();
            let texts: Vec<String> = (0..n)
                .map(|i| {
                    list.GetCandidate(i)
                        .unwrap()
                        .GetString()
                        .unwrap()
                        .to_string()
                })
                .collect();
            assert_eq!(texts, vec!["আমি", "dict-only"]);
        }
    }

    #[test]
    fn session_seeds_engine_with_committed_source() {
        let svc = service();
        let source = "ami".to_string();
        let options = EngineOptions::default();
        let text = {
            let mut engine = svc.engine.borrow_mut();
            crate::edit_session::seed_reconversion_engine(&mut engine, &source, options)
        };
        assert_eq!(text, "আমি");
        let engine = svc.engine.borrow();
        assert_eq!(engine.buffer(), "ami");
        assert!(
            engine.last_candidates().contains(&"আমি".to_string()),
            "candidates were {:?}",
            engine.last_candidates()
        );
    }

    #[test]
    fn reconvert_without_a_session_does_not_seed_engine() {
        let svc = service();
        svc.record_commit_source(commit_source("ami", "আমি"));
        let reconv = reconversion(&svc);
        let range = test_range("আমি");
        unsafe {
            reconv.Reconvert(&range).unwrap();
        }
        assert_eq!(
            svc.engine.borrow().buffer(),
            "",
            "no session ran, so the engine must not advance"
        );
    }

    #[test]
    fn fresh_service_refuses_reconversion() {
        let svc = service();
        let reconv = reconversion(&svc);
        let range = test_range("");
        unsafe {
            let mut out: Option<ITfRange> = None;
            let mut convertable = windows::core::BOOL(1);
            assert_eq!(
                reconv
                    .QueryRange(&range, &mut out, &mut convertable)
                    .unwrap_err()
                    .code(),
                E_FAIL
            );
            assert_eq!(convertable, windows::core::BOOL(0));
            assert!(out.is_none());
            assert_eq!(reconv.GetReconversion(&range).unwrap_err().code(), E_FAIL);
            assert_eq!(reconv.Reconvert(&range).unwrap_err().code(), E_FAIL);
        }
    }

    #[test]
    fn ring_caps_at_sixteen() {
        let svc = service();
        for i in 0..20 {
            svc.record_commit_source(commit_source(&format!("w{i}"), ""));
        }
        let ring = svc.reconversion_ring.borrow();
        assert_eq!(ring.len(), crate::service::MAX_RECONVERSION_HISTORY);
        assert_eq!(ring.back().map(|e| e.source.as_str()), Some("w19"));
        assert_eq!(ring.front().map(|e| e.source.as_str()), Some("w4"));
    }
}

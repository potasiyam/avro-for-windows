//! TSF edit sessions — the only place a document is mutated. The in-progress
//! word lives in an `ITfComposition` rewritten per keystroke; the engine
//! advances inside `DoEditSession`, never in the key sink.

use std::cell::{Cell, RefCell};
use std::mem::ManuallyDrop;
use std::rc::Rc;

use avro_keyboard_parser::{Engine, EngineOptions};
use windows::core::{implement, ComObjectInner, Interface, Result, BOOL};
use windows::Win32::Foundation::E_FAIL;
use windows::Win32::UI::TextServices::*;

use crate::reconversion::MAX_RANGE_TEXT_UNITS;
use crate::service::TextService_Impl;

/// What an edit session should do. The engine input is carried here and fed to
/// the engine *inside* `DoEditSession` so the engine only advances when the
/// session actually runs.
#[derive(Clone, Debug)]
pub(crate) enum SessionAction {
    /// Feed this character to the engine (`translate`) and rewrite the
    /// preedit (starting a composition on the first key of a word).
    Char(char),
    /// Feed an already key-map-substituted SEQUENCE to the engine
    /// (`translate_seq`) — the keys whose classic route is a multi-char
    /// string: VK_DECIMAL's `AddStr('.`')` (audit #118, F-1).
    CharSeq(&'static str),
    /// Backspace the engine and rewrite the preedit; an emptied buffer
    /// cancels the composition (classic backspace deletes the word).
    Backspace,
    /// Finalize the current word: the composition range already holds the
    /// current output — end the composition and reset the engine. Fired on
    /// word-ending pass-through keys, ESC (classic commit-and-stay) and
    /// focus loss.
    Commit,
    /// #131: commit and append the separator INSIDE the session, so the
    /// ordering survives hosts that defer the edit session (a pass-through
    /// key would be inserted by the app at the pre-commit caret first).
    CommitThenInsert(String),
    /// Cycle the candidate selection forward (`frmPrevW.SelectNextItem`) and
    /// rewrite the preedit with the newly selected text.
    SelectNext,
    /// Cycle the candidate selection backward (`SelectPrevItem`).
    SelectPrev,
    /// Jump the selection a PAGE forward (PageUp/PageDown list navigation —
    /// long lists show at most `visible_row_count` rows).
    SelectPageNext,
    /// Jump the selection a PAGE backward.
    SelectPagePrev,
    /// Jump the selection to a specific index (mouse click, classic
    /// `SelectNItem`/`ListClick`).
    SelectIndex(usize),
    /// A prediction row was picked (digit/click): insert `word + " "` at
    /// the caret WITHOUT a composition (ITfInsertAtSelection) and re-enter
    /// the Predicting state with refreshed predictions (chained).
    PredictSelect(usize),
    /// Shell reconversion (#176): seed the engine with a committed word's
    /// roman source INSIDE `DoEditSession` (never in the COM method — the
    /// engine only advances when a session actually runs), then reopen the
    /// composition over the supplied committed range. `expected` is the
    /// retained `CommitSource` output: the session re-verifies the range
    /// text under its granted cookie against it BEFORE seeding or writing
    /// (#197 TOCTOU close — the host can flip the selection between
    /// `Reconvert`'s read-only verification and this session running).
    Reconvert {
        source: String,
        options: EngineOptions,
        expected: String,
        range: Option<ITfRange>,
    },
}

/// `ITfEditSession` impl. Holds a raw pointer to the owning `TextService_Impl`
/// plus the action. MSCTF runs queued sessions (`TF_ES_ASYNC` retry path)
/// whenever the host next grants a document lock — which can be AFTER
/// `Deactivate` released the service-side references, so the session pins
/// the service itself via `keep_alive` (same discipline as
/// CandidateUIElement/LangBarButton/CompositionSink).
#[implement(ITfEditSession)]
pub(crate) struct EditSession {
    svc: *const TextService_Impl,
    /// Strong ref keeping `svc` valid for exactly the session's lifetime
    /// (no cycle: the service never holds sessions). A strong interface pin
    /// works identically to the IUnknown keep-alives elsewhere.
    #[allow(dead_code)]
    keep_alive: ITfTextInputProcessorEx,
    context: ITfContext,
    action: SessionAction,
    /// Did `DoEditSession` actually run? The sync→async retry decision keys on
    /// the callback having run, not on HRESULTs (sakura: a host may refuse the
    /// synchronous lock either as the outer HRESULT or as the returned session
    /// HRESULT).
    ran: Rc<Cell<bool>>,
    /// Activation epoch at request time. A queued session granted after
    /// Deactivate (or a later Activate) is stale: the engine was reset and
    /// the context belongs to the old activation. `DoEditSession` drops it.
    epoch: u64,
}

impl EditSession {
    pub(crate) fn new(
        svc: *const TextService_Impl,
        keep_alive: ITfTextInputProcessorEx,
        context: ITfContext,
        action: SessionAction,
        ran: Rc<Cell<bool>>,
        epoch: u64,
    ) -> Self {
        Self {
            svc,
            keep_alive,
            context,
            action,
            ran,
            epoch,
        }
    }
}

/// Read-only edit session for `ITfTextLayoutSink::OnLayoutChange`: a layout
/// callback carries no edit cookie, but `GetTextExt` needs a document lock to
/// return the fresh composition box. This session obtains a real `ec` and
/// delegates to `capture_caret_anchor` — the exact capture the keystroke path
/// uses — so a host scroll/reflow re-anchors the candidate strip correctly.
/// Mirrors `ReadScopeSession` (input_scope.rs); fail-open, no async retry.
#[implement(ITfEditSession)]
pub(crate) struct LayoutAnchorSession {
    svc: *const TextService_Impl,
    /// Strong ref keeping `svc` valid for exactly the session's lifetime
    /// (same keep-alive discipline as `EditSession`/`CompositionSink`).
    #[allow(dead_code)]
    keep_alive: ITfTextInputProcessorEx,
    context: ITfContext,
}

impl LayoutAnchorSession {
    pub(crate) fn new(
        svc: *const TextService_Impl,
        keep_alive: ITfTextInputProcessorEx,
        context: ITfContext,
    ) -> Self {
        Self {
            svc,
            keep_alive,
            context,
        }
    }
}

impl ITfEditSession_Impl for LayoutAnchorSession_Impl {
    fn DoEditSession(&self, ec: u32) -> Result<()> {
        // SAFETY: `svc` points at the TextService_Impl that created this session; the child is kept alive by `keep_alive` and TSF invokes it only on the service's apartment thread while that pointer is valid (same discipline as EditSession/CompositionSink).
        let svc = unsafe { &*self.svc };
        // `capture_caret_anchor` clones every binding before a TSF call and
        // scopes its RefCell borrows to single statements — no borrow crosses
        // a COM call here.
        svc.capture_caret_anchor(&self.context, ec);
        Ok(())
    }
}

/// Read-only session for `ITfFnReconversion`: `ITfRange::GetText` needs a
/// real edit cookie (`ec=0` → `TF_E_NOLOCK`), and QueryRange is synchronous,
/// so the text check rides a `TF_ES_READ | TF_ES_SYNC` session over the
/// shell's range. Results land in caller-owned cells — no service pointer and
/// no borrow across the COM call (the AGENTS panic-safety rule).
#[implement(ITfEditSession)]
pub(crate) struct RangeTextSession {
    range: ITfRange,
    text: Rc<RefCell<Option<String>>>,
    ran: Rc<Cell<bool>>,
}

impl RangeTextSession {
    pub(crate) fn new(
        range: ITfRange,
        text: Rc<RefCell<Option<String>>>,
        ran: Rc<Cell<bool>>,
    ) -> Self {
        Self { range, text, ran }
    }
}

impl ITfEditSession_Impl for RangeTextSession_Impl {
    fn DoEditSession(&self, ec: u32) -> Result<()> {
        self.ran.set(true);
        let mut buf = [0u16; MAX_RANGE_TEXT_UNITS];
        let mut cch = 0u32;
        // SAFETY: `ec` is the real cookie granted for this synchronous
        // read-only session; the range ref is owned by the session.
        unsafe { self.range.GetText(ec, 0, &mut buf, &mut cch)? };
        *self.text.borrow_mut() = Some(String::from_utf16_lossy(
            &buf[..(cch as usize).min(buf.len())],
        ));
        Ok(())
    }
}

/// Read/write edit session that never writes: answers whether the focused
/// context is a real text-input context (#24). TSF activates a TIP on ANY
/// hwnd focus (image viewers included), so foreground ownership alone puts
/// the floating mode pill over non-text windows at arbitrary coordinates;
/// this probe supplies the missing text-input signal from the focused
/// document itself. The answer lands in a caller-owned cell at the END of
/// `DoEditSession` (no COM call while a borrow is held).
#[implement(ITfEditSession)]
pub(crate) struct EditableContextSession {
    context: ITfContext,
    /// One-shot answer: `None` = the session never ran (request refused).
    editable: Rc<Cell<Option<bool>>>,
}

impl ITfEditSession_Impl for EditableContextSession_Impl {
    fn DoEditSession(&self, ec: u32) -> Result<()> {
        let editable = (|| -> Result<bool> {
            let ctx = &self.context;
            let mut sel = [TF_SELECTION::default()];
            let mut fetched = 0u32;
            // SAFETY: focused-selection read under the cookie granted for this session; out-array is a local.
            unsafe { ctx.GetSelection(ec, TF_DEFAULT_SELECTION, &mut sel, &mut fetched)? };
            // MSDN: the caller must release TF_SELECTION.range. windows-rs
            // wraps it in ManuallyDrop; take it out so the value is dropped
            // (releasing the COM reference) instead of leaked.
            let range = unsafe { ManuallyDrop::take(&mut sel[0].range) };
            if fetched == 0 {
                // Nothing was written: the array default is
                // ManuallyDrop(None), so there is nothing to release.
                return Ok(false); // no focused range: non-text surface
            }
            // SAFETY: GetSelection filled sel[0].range for the fetched count;
            // the owned interface was taken above so it is released on every
            // path (the windows-rs out-param struct never drops it).
            let Some(range) = range else {
                return Ok(false);
            };
            // Editable-range read test: a text range answers a text read
            // under the cookie (the non-text case had no range at all).
            let mut buf = [0u16; 1];
            let mut cch = 0u32;
            // SAFETY: reads at most one UTF-16 unit from the session's own focused range into a local buffer.
            unsafe { range.GetText(ec, 0, &mut buf, &mut cch)? };
            // The granted session plus a readable focused range prove a
            // text context. Read-only documents never reach here: the
            // READWRITE request returns TS_E_READONLY in phrSession
            // (MSDN), so DoEditSession does not run - see
            // `context_is_editable`.
            Ok(true)
        })()
        .unwrap_or(false);
        self.editable.set(Some(editable));
        Ok(())
    }
}

/// #24 gate input for the mode pill: does `ctx` expose an editable text
/// range? Requests [`EditableContextSession`] as a synchronous read/write
/// session (it never writes) on the focused context. Any refusal or
/// unreadable answer is `false` — fail CLOSED for visibility (a missing pill
/// is recoverable; a stuck overlay over a non-text app is the reported bug).
/// Same approved deviation as the input-scope read: no async retry.
///
/// Cost: one synchronous edit session per focus change / context push or
/// pop. That is a document-lock round-trip on the TIP thread, but it runs
/// only on focus transitions (never per keystroke), and the mode-pill gate
/// is the only consumer. Acceptable: hiding a floating overlay on every
/// non-text surface is worth one short lock per focus move, and the
/// push/pop re-probe is skipped when the context is unchanged
/// (`service::TextService_Impl::probe_pill_editable_context`).
pub(crate) fn context_is_editable(client_id: u32, ctx: &ITfContext) -> bool {
    let editable = Rc::new(Cell::new(None));
    let session = EditableContextSession {
        context: ctx.clone(),
        editable: editable.clone(),
    };
    let session: ITfEditSession = session.into_object().into_interface();
    // TF_ES_READWRITE, not TF_ES_READ (review probe): the session only
    // READS, but the read-only signal depends on the write request. MSDN
    // RequestEditSession: "If the TF_ES_READWRITE flag is specified and the
    // document is read-only, [phrSession] receives TS_E_READONLY." A
    // TF_ES_READ request is granted on a read-only document too, so the
    // pill would show over a read-only surface - the maintainer's decision
    // is to hide it. Likewise MSDN InWriteSession is FALSE during any
    // read-only session ("Receives zero if the client does not have an edit
    // session or has a read-only edit session"), so a read lock cannot
    // distinguish writable from read-only either. A read lock is less
    // contentious, but it drops exactly the signal this gate exists for.
    // SAFETY: session request on the live context with explicit sync read/write flags; no RefCell borrow spans the COM call (AGENTS panic-safety rule).
    match unsafe { ctx.RequestEditSession(client_id, &session, TF_ES_READWRITE | TF_ES_SYNC) } {
        // Explicit read-only decision (maintainer): a read-only text
        // context hides the pill - fail closed like every other refusal.
        // TSF reports this in phrSession and never runs DoEditSession.
        Ok(hr) if hr == TS_E_READONLY => {
            crate::alog!(
                "pill gate: edit session not granted hr=0x{:08X} editable={:?} - hidden",
                hr.0,
                editable.get()
            );
            false
        }
        Ok(hr) => {
            // TSF reports the remaining refusals (TF_E_SYNCHRONOUS,
            // TF_E_LOCKED) in phrSession, not as Err: log them, or a
            // silently hidden pill is undebuggable. TS_E_READONLY never
            // reaches this arm - it is decided in its own arm above.
            if hr.0 != 0 {
                crate::alog!(
                    "pill gate: edit session not granted hr=0x{:08X} editable={:?} - hidden",
                    hr.0,
                    editable.get()
                );
            } else {
                // Granted: the read-only decision rested entirely on
                // phrSession (a READWRITE request returns TS_E_READONLY and
                // never runs DoEditSession), so a granted session means the
                // document was writable and DoEditSession's answer is the
                // range-readability verdict.
                crate::alog!(
                    "pill gate: granted, read-only decided in phrSession editable={:?}",
                    editable.get()
                );
            }
            editable.get().unwrap_or(false)
        }
        Err(e) => {
            crate::alog!("pill gate: edit session refused hr={:?} - hidden", e.code());
            false
        }
    }
}

/// Outcome of [`request_with_sync_fallback`].
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum EditRequestState {
    /// The session callback ran synchronously.
    Ran,
    /// The session was queued; the callback will run later.
    Queued,
}

/// Sakura's edit-session discipline: try `TF_ES_SYNC | access` first; if
/// the callback did NOT run, retry exactly once with `TF_ES_ASYNC | access`.
/// Never `TF_ES_ASYNCDONTCARE` (inline callback re-enters the host
/// mid-keystroke).
pub(crate) fn request_with_sync_fallback<Request, CallbackRan>(
    mut request: Request,
    mut callback_ran: CallbackRan,
) -> Result<EditRequestState>
where
    Request: FnMut(TF_CONTEXT_EDIT_CONTEXT_FLAGS) -> Result<()>,
    CallbackRan: FnMut() -> bool,
{
    match request(TF_ES_SYNC | TF_ES_READWRITE) {
        // The callback ran to completion; propagate its outcome.
        Ok(()) if callback_ran() => return Ok(EditRequestState::Ran),
        Err(e) if callback_ran() => return Err(e),
        // Refused (outer error, or an error HRESULT with the callback not
        // run): the action is still owned by the session object — retry once
        // as a queued async request.
        Ok(()) | Err(_) => {}
    }
    request(TF_ES_ASYNC | TF_ES_READWRITE)?;
    Ok(if callback_ran() {
        EditRequestState::Ran
    } else {
        EditRequestState::Queued
    })
}

/// Seed the live engine with a committed word's roman source for shell
/// reconversion (#176). Called ONLY from the `Reconvert` edit-session arm so
/// the engine advances exactly when — and only when — the session runs
/// (crates/tsf/AGENTS.md: engine advances inside DoEditSession). Pure seam so
/// the seeding behavior is directly testable without live TSF.
pub(crate) fn seed_reconversion_engine(
    engine: &mut Engine,
    source: &str,
    options: EngineOptions,
) -> String {
    engine.options = options;
    engine.translate_seq(source)
}

/// #197 in-cookie read of the reconversion range: `ITfRange::GetText` with
/// the edit cookie the session itself holds — the same document lock the
/// `SetText` in `reopen_reconversion` takes, which is what closes the
/// TOCTOU window (the read in `Reconvert`'s separate read-only session can
/// observe text the host then flips before this one runs). Bounded by the
/// reconversion lane's `MAX_RANGE_TEXT_UNITS`; a range longer than the
/// buffer truncates and therefore mismatches — it cannot be a one-word
/// commit. `None` = unreadable. `pub(crate)` so the read shape is directly
/// testable against a fake range without live TSF (same seam pattern as
/// `seed_reconversion_engine`).
pub(crate) fn range_text_under_cookie(ec: u32, range: &ITfRange) -> Option<String> {
    let mut buf = [0u16; MAX_RANGE_TEXT_UNITS];
    let mut cch = 0u32;
    // SAFETY: `ec` is the live edit cookie granted to this session; the range ref is owned by the session and the stack buffer outlives the call.
    unsafe { range.GetText(ec, 0, &mut buf, &mut cch).ok()? };
    Some(String::from_utf16_lossy(
        &buf[..(cch as usize).min(buf.len())],
    ))
}

/// #197 TOCTOU decision core: the in-cookie re-verify passes ONLY an exact
/// match between the re-read range text and the retained `CommitSource`
/// output. A flipped selection (the TOCTOU case) AND an unreadable range
/// both fail — fail-closed, the `refuse()`/`E_FAIL` stance of
/// reconversion.rs: never replace text we have not verified. Pure seam so
/// the abort contract is pinned by tests without live TSF.
fn reconversion_range_verified(read: Option<&str>, expected: &str) -> bool {
    read == Some(expected)
}

impl EditSession_Impl {
    /// Rewrite the preedit (first key of a word starts a composition at the
    /// caret; empty text cancels). Content follows the `LatinPreedit`
    /// presentation: OFF = converted Bangla inline, ON = raw Latin buffer
    /// with the final Bangla written at commit (`LatinPreeditHosts` adds
    /// per-EXE overrides for known broken renderers).
    // SAFETY: runs inside DoEditSession holding the synchronous edit cookie `ec` TSF granted for this session; the composition range belongs to that session and is valid for `ec`'s duration.
    unsafe fn update_composition(&self, svc: &TextService_Impl, ec: u32, text: &str) -> Result<()> {
        if text.is_empty() {
            return self.cancel_composition(svc, ec);
        }
        let preedit: String = if svc.latin_preedit() {
            let buf = svc.engine.borrow().buffer().to_string();
            if buf.is_empty() {
                text.to_string()
            } else {
                buf
            }
        } else {
            text.to_string()
        };
        if svc.composition().is_none() {
            let ias: ITfInsertAtSelection = self.context.cast()?;
            let range = ias.InsertTextAtSelection(ec, TF_IAS_QUERYONLY, &[])?;
            let ctx_comp: ITfContextComposition = self.context.cast()?;
            let sink = svc.composition_sink();
            let started = ctx_comp.StartComposition(ec, &range, &sink);
            match &started {
                Ok(comp) => svc.set_composition(comp.clone()),
                Err(e) => crate::alog!("StartComposition failed: {e}"),
            }
            started?;
        }
        if let Some(comp) = svc.composition() {
            let range = comp.GetRange()?;
            let utf16: Vec<u16> = preedit.encode_utf16().collect();
            range.SetText(ec, 0, &utf16)?;
            // Display attribute (styling): hosts that consume
            // GUID_PROP_ATTRIBUTE render the preedit with our thin solid
            // underline (Terminal honors styles/colors). Best-effort.
            svc.apply_display_attribute(&self.context, ec, &range);
            if !svc.latin_preedit() {
                // Tell the host the preedit language (GUID_PROP_LANGID): a
                // host that can't itemize the run otherwise renders with a
                // fallback that skips the Indic
                // shaper. (Latin preedit: nothing to itemize — skip.)
                // SAFETY: COM call on an interface obtained/validated above in the same function; out-params are locals; failures are handled, never unwrapped.
                unsafe {
                    if let Ok(prop) = self.context.GetProperty(&GUID_PROP_LANGID) {
                        let var = windows::Win32::System::Variant::VARIANT::from(
                            crate::BANGLA_LANGID as i32,
                        );
                        if let Err(e) = prop.SetValue(ec, &range, &var) {
                            crate::alog!("SetCompositionLanguage failed: {e}");
                        }
                    }
                }
            }
            set_caret_to_range_end(ec, &self.context, &range)?;
        }
        Ok(())
    }

    /// Finalize the word: ensure the composition range holds the FINAL
    /// Bangla (Latin-preedit hosts: swap the raw buffer now), place the
    /// caret, and end the composition. Ownership-drop BEFORE
    /// `EndComposition` (our own end fires the sink synchronously).
    // SAFETY: runs inside DoEditSession with cookie `ec`; final text is already in the composition range, EndComposition drops ownership BEFORE the call (our sink re-entrancy rule).
    unsafe fn commit_composition(
        &self,
        svc: &TextService_Impl,
        ec: u32,
        sep: Option<&str>,
    ) -> Result<()> {
        let comp = svc.take_composition();
        if let Some(comp) = &comp {
            if let Ok(range) = comp.GetRange() {
                if sep.is_some() || svc.latin_preedit() {
                    // Replace the raw Latin buffer with the final Bangla
                    // BEFORE ending (where MS phonetic IMEs convert). Read
                    // the engine's output before the reset below. Final
                    // text: engine output for the buffer; fall back to the
                    // range's current text (composition display) when the
                    // engine has nothing — sealing the separator onto
                    // whatever the word became.
                    let base = svc
                        .final_output()
                        .or_else(|| range_text_under_cookie(ec, &range));
                    if let Some(mut text) = base {
                        if let Some(sep) = sep {
                            text.push_str(sep);
                        }
                        let utf16: Vec<u16> = text.encode_utf16().collect();
                        if let Err(e) = range.SetText(ec, 0, &utf16) {
                            crate::alog!("latin-preedit final SetText failed: {e}");
                        }
                    }
                }
                // Snap the caret to the word end ONLY when the user hasn't
                // moved it away (a click elsewhere finalizes via the
                // TextEditSink and the click position wins). A separator
                // commit (#131) snaps unconditionally: the word end is
                // where the in-session text was just sealed.
                if sep.is_some() || !svc.selection_outside(&self.context, ec, &range) {
                    let _ = set_caret_to_range_end(ec, &self.context, &range);
                }
            }
            if let Err(e) = comp.EndComposition(ec) {
                crate::alog!("EndComposition failed: {e}");
            }
        }
        // #176: capture the roman source BEFORE `commit` clears the buffer —
        // this is what the shell's reconversion function replays. Pure
        // side-channel; commit semantics are unchanged.
        if svc.is_composing() {
            if let Some(entry) = svc.capture_commit_source() {
                svc.record_commit_source(entry);
            }
        }
        if svc.is_composing() {
            // Record the word that actually landed in the document, then
            // clear — `commit` keeps the history that `reset` would wipe.
            let final_output = svc.final_output();
            // Chain into the Predicting state: predictions surface via
            // refresh_candidate_window on OnEndEdit. Inert without Predict=on.
            svc.engine.borrow_mut().commit(final_output.as_deref());
            svc.engine.borrow_mut().enter_predicting();
        }
        svc.clear_caret_anchor(); // next word re-anchors at its own line
        crate::alog!("DoEditSession Commit");
        Ok(())
    }

    /// Reopen a composition for shell reconversion (#176). Runs INSIDE
    /// `DoEditSession`, so `ec` is a live edit cookie — `StartComposition`/
    /// `GetRange`/`SetText` use the same verified shapes as
    /// `update_composition`. The caller has already cloned every needed value
    /// out of the service's `RefCell`s; no borrow spans a TSF call here.
    // SAFETY: `ec` is the synchronous edit cookie granted for this session; `range` is the caller-supplied committed range, used only while the cookie is live. All COM calls are best-effort with logged failures — never unwrapped.
    unsafe fn reopen_reconversion(
        &self,
        svc: &TextService_Impl,
        ec: u32,
        source: &str,
        options: EngineOptions,
        expected: &str,
        range: Option<&ITfRange>,
    ) -> Result<()> {
        // #197 TOCTOU close: `Reconvert` verified this range in its own
        // read-only session, but a host can flip the selection between that
        // read and this session's granted cookie (a queued TF_ES_ASYNC
        // session can run much later). Re-verify HERE — under the same
        // cookie the SetText below uses, so the read and the write share
        // one lock — against the retained CommitSource output. A mismatch
        // (or an unreadable range) aborts BEFORE any seeding or SetText:
        // fail-closed like reconversion.rs's refuse()/E_FAIL — never
        // replace text we have not verified, never strand a seeded buffer
        // with no composition.
        if let Some(range) = range {
            if !reconversion_range_verified(range_text_under_cookie(ec, range).as_deref(), expected)
            {
                crate::alog!("reconversion: in-session range text mismatch -> abort");
                return Err(E_FAIL.into());
            }
        }
        // Seed HERE, under the edit cookie — never in the COM method, which
        // may never get a session. The borrow is dropped before any TSF call.
        let text = {
            let mut engine = svc.engine.borrow_mut();
            seed_reconversion_engine(&mut engine, source, options)
        };
        if text.is_empty() {
            return self.cancel_composition(svc, ec);
        }
        let mirror: String = if svc.latin_preedit() {
            svc.engine.borrow().buffer().to_string()
        } else {
            text.to_string()
        };
        // Prefer the committed range the shell handed us. It may be stale
        // (the commit just ended its composition), so failures fall back to
        // the caret-based start used by every normal keystroke.
        if let Some(range) = range {
            if svc.composition().is_none() {
                let ctx_comp: ITfContextComposition = self.context.cast()?;
                let sink = svc.composition_sink();
                match ctx_comp.StartComposition(ec, range, &sink) {
                    Ok(comp) => svc.set_composition(comp),
                    Err(e) => crate::alog!("reconvert StartComposition failed: {e}"),
                }
            }
        }
        if svc.composition().is_none() {
            return self.update_composition(svc, ec, &text);
        }
        if let Some(comp) = svc.composition() {
            match comp.GetRange() {
                Ok(r) => {
                    let utf16: Vec<u16> = mirror.encode_utf16().collect();
                    if let Err(e) = r.SetText(ec, 0, &utf16) {
                        crate::alog!("reconvert SetText failed: {e}");
                    }
                    svc.apply_display_attribute(&self.context, ec, &r);
                    let _ = set_caret_to_range_end(ec, &self.context, &r);
                }
                Err(e) => crate::alog!("reconvert GetRange failed: {e}"),
            }
        }
        Ok(())
    }

    /// Cancel the word: clear the preedit and end the composition
    /// (backspace emptied the buffer). The sink keep-alive lives for the
    /// service lifetime, so nothing to restore.
    // SAFETY: runs inside DoEditSession with cookie `ec`; the owned composition object is released through ITfContextComposition on the still-valid session range.
    unsafe fn cancel_composition(&self, svc: &TextService_Impl, ec: u32) -> Result<()> {
        let comp = svc.take_composition();
        if let Some(comp) = &comp {
            if let Ok(range) = comp.GetRange() {
                let _ = range.SetText(ec, 0, &[]);
                let _ = set_caret_to_range_end(ec, &self.context, &range);
            }
            if let Err(e) = comp.EndComposition(ec) {
                crate::alog!("EndComposition (cancel) failed: {e}");
            }
        }
        if svc.is_composing() {
            svc.engine.borrow_mut().reset();
        }
        crate::alog!("DoEditSession Cancel (empty)");
        Ok(())
    }
}

/// Page step for [`SessionAction::SelectPageNext`]/`SelectPagePrev`:
/// move the selection by one visible page (clamped to the list — paging
/// never wraps, matching every mainstream IME's PageUp/PageDown).
fn page_step(engine: &mut avro_keyboard_parser::Engine, dir: i32) -> Option<String> {
    let count = engine.last_candidates().len();
    if count == 0 {
        return None;
    }
    let page = crate::candidate_window::visible_row_count(count).max(1) as i32;
    let cur = engine.selected_index().unwrap_or(0) as i32;
    let target = (cur + dir * page).clamp(0, count as i32 - 1) as usize;
    engine.select_candidate(target)
}

impl ITfEditSession_Impl for EditSession_Impl {
    fn DoEditSession(&self, ec: u32) -> Result<()> {
        self.ran.set(true);
        // SAFETY: `svc` points at the TextService_Impl that created this child object; the child is kept alive by the service's IUnknown hold and TSF invokes it only on the service's apartment thread while that pointer is valid (see the constructor that received it).
        let svc = unsafe { &*self.svc };
        // A queued TF_ES_ASYNC session can be granted AFTER Deactivate (the
        // session's keep_alive is then the only live reference) and even after
        // a later Activate: the engine was reset and this context belongs to
        // the old activation. Dropping it here is what keeps the next
        // activation from starting with a stale buffer/composition.
        if self.epoch != svc.activation_epoch() {
            crate::alog!(
                "edit session from a stale activation dropped (epoch {} != {})",
                self.epoch,
                svc.activation_epoch()
            );
            return Ok(());
        }
        let result = unsafe {
            match self.action.clone() {
                // Advance the engine INSIDE the session — only when it
                // actually runs — then mirror the new output into the
                // preedit. The engine borrow ends before any TSF call.
                SessionAction::Char(ch) => {
                    // Parser stage alone (translate = engine + candidate
                    // pipeline), vs the whole-keystroke total logged at the
                    // end of the session.
                    let stage_t0 = std::time::Instant::now();
                    let text = svc.engine.borrow_mut().translate(ch);
                    let (hits, misses) =
                        avro_keyboard_parser::phonetic_search::pattern_cache_stats();
                    crate::alog!(
                        "keystroke: engine stage {:?} µs out_chars={} pattern_cache {}/{} hits",
                        stage_t0.elapsed().as_micros(),
                        text.chars().count(),
                        hits,
                        hits + misses
                    );
                    self.update_composition(svc, ec, &text)
                }
                SessionAction::CharSeq(seq) => {
                    // Same stage logging as Char (identical format string —
                    // log-gate allowlisted); the only difference is the
                    // multi-char feed (classic `AddStr(Str)`).
                    let stage_t0 = std::time::Instant::now();
                    let text = svc.engine.borrow_mut().translate_seq(seq);
                    let (hits, misses) =
                        avro_keyboard_parser::phonetic_search::pattern_cache_stats();
                    crate::alog!(
                        "keystroke: engine stage {:?} µs out_chars={} pattern_cache {}/{} hits",
                        stage_t0.elapsed().as_micros(),
                        text.chars().count(),
                        hits,
                        hits + misses
                    );
                    self.update_composition(svc, ec, &text)
                }
                SessionAction::Backspace => {
                    let text = svc.engine.borrow_mut().backspace();
                    self.update_composition(svc, ec, &text)
                }
                SessionAction::PredictSelect(idx) => {
                    // Engine advances INSIDE the session; the borrow ends
                    // before any TSF COM call (panic-safety rule).
                    let picked = svc.engine.borrow_mut().pick_prediction(idx);
                    if let Some(text) = picked {
                        let utf16: Vec<u16> = text.encode_utf16().collect();
                        let ias: ITfInsertAtSelection = self.context.cast()?;
                        // No TF_IAS_QUERYONLY: actually insert at the caret
                        // (zero flags = insert; QUERYONLY only returns a range).
                        let range = ias.InsertTextAtSelection(
                            ec,
                            INSERT_TEXT_AT_SELECTION_FLAGS(0),
                            &utf16,
                        )?;
                        let _ = set_caret_to_range_end(ec, &self.context, &range);
                        crate::alog!("DoEditSession PredictSelect({idx})");
                    }
                    Ok(())
                }
                SessionAction::Commit => self.commit_composition(svc, ec, None),
                SessionAction::CommitThenInsert(sep) => {
                    self.commit_composition(svc, ec, Some(&sep))
                }
                SessionAction::Reconvert {
                    source,
                    options,
                    expected,
                    range,
                } => self.reopen_reconversion(svc, ec, &source, options, &expected, range.as_ref()),
                // Manual candidate selection: cycle the engine's list,
                // persist the remembered choice, rewrite the preedit.
                SessionAction::SelectNext
                | SessionAction::SelectPrev
                | SessionAction::SelectPageNext
                | SessionAction::SelectPagePrev
                | SessionAction::SelectIndex(_) => {
                    let mut engine = svc.engine.borrow_mut();
                    let picked = match self.action {
                        SessionAction::SelectPrev => engine.select_prev(),
                        SessionAction::SelectIndex(i) => engine.select_candidate(i),
                        SessionAction::SelectPageNext => page_step(&mut engine, 1),
                        SessionAction::SelectPagePrev => page_step(&mut engine, -1),
                        _ => engine.select_next(),
                    };
                    if picked.is_some() {
                        // Classic saves CandidateOptions.dat on exit
                        // (:1508-1532); we persist per selection, off this
                        // thread — never hold the document lock across
                        // %APPDATA% I/O.
                        crate::settings::save_candidate_options_async(engine.candidate_dict());
                    }
                    drop(engine);
                    match picked {
                        Some(text) => self.update_composition(svc, ec, &text),
                        None => Ok(()),
                    }
                }
            }
        };
        // Mirror the post-session engine state into the candidate window
        // (show/update/hide) and capture the caret anchor inside the session
        // via GetTextExt (primary positioning source). No engine borrow is
        // held across these.
        svc.capture_caret_anchor(&self.context, ec);
        svc.refresh_candidate_window();
        // Whole-keystroke wall time (process_key entry → session done:
        // engine + SetText + GetTextExt + candidate paint). Includes any
        // SYNC→ASYNC retry gap — outliers are host scheduling, and are real
        // user-perceived cost.
        if let Some(t0) = svc.keystroke_t0.replace(None) {
            crate::alog!("keystroke: total {:?} µs", t0.elapsed().as_micros());
        }
        result
    }
}

/// Set the selection to an empty range (caret) at the end of `range`.
// SAFETY: `ctx`/`range` are the live session objects valid for edit cookie `ec`; the TF_SELECTION array is a local with ManuallyDrop per the windows-rs ownership contract.
fn set_caret_to_range_end(ec: u32, ctx: &ITfContext, range: &ITfRange) -> Result<()> {
    unsafe {
        let caret = range.Clone()?;
        caret.Collapse(ec, TF_ANCHOR_END)?;
        let sel = [TF_SELECTION {
            range: ManuallyDrop::new(Some(caret)),
            style: TF_SELECTIONSTYLE {
                ase: TF_AE_NONE,
                fInterimChar: BOOL(0),
            },
        }];
        ctx.SetSelection(ec, &sel)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::Error;
    use windows::Win32::Foundation::{E_FAIL, E_UNEXPECTED};

    #[test]
    fn sync_success_runs_once() {
        let calls = std::cell::RefCell::new(Vec::new());
        let ran = std::cell::Cell::new(false);
        let state = request_with_sync_fallback(
            |flags| {
                calls.borrow_mut().push(flags);
                if flags == TF_ES_SYNC | TF_ES_READWRITE {
                    ran.set(true);
                    Ok(())
                } else {
                    panic!("async must not be requested after a ran sync")
                }
            },
            || ran.get(),
        )
        .unwrap();
        assert_eq!(state, EditRequestState::Ran);
        assert_eq!(&*calls.borrow(), &[TF_ES_SYNC | TF_ES_READWRITE]);
    }

    #[test]
    fn refused_synchronous_request_issues_exactly_one_async_retry() {
        // sakura: a host may refuse the sync lock as the OUTER HRESULT or as
        // the returned session HRESULT — both must retry async exactly once.
        let calls = std::cell::RefCell::new(Vec::new());
        let ran = std::cell::Cell::new(false);
        let state = request_with_sync_fallback(
            |flags| {
                calls.borrow_mut().push(flags);
                if flags == TF_ES_SYNC | TF_ES_READWRITE {
                    Err(Error::from(E_UNEXPECTED)) // outer refusal
                } else {
                    ran.set(true); // queued async then runs inline for the test
                    Ok(())
                }
            },
            || ran.get(),
        )
        .unwrap();
        assert_eq!(state, EditRequestState::Ran);
        assert_eq!(
            &*calls.borrow(),
            &[TF_ES_SYNC | TF_ES_READWRITE, TF_ES_ASYNC | TF_ES_READWRITE]
        );
    }

    #[test]
    fn inner_hresult_failure_without_run_still_retries_async() {
        // The sync request "succeeds" as a call but returns a failed session
        // HRESULT and the callback did not run: retry async (sakura case).
        let calls = std::cell::RefCell::new(Vec::new());
        let ran = std::cell::Cell::new(false);
        let state = request_with_sync_fallback(
            |flags| {
                calls.borrow_mut().push(flags);
                if flags == TF_ES_SYNC | TF_ES_READWRITE {
                    Err(Error::from(E_FAIL)) // treated as refusal (not run)
                } else {
                    Ok(()) // queued: callback has not run
                }
            },
            || ran.get(),
        )
        .unwrap();
        assert_eq!(state, EditRequestState::Queued);
        assert_eq!(
            &*calls.borrow(),
            &[TF_ES_SYNC | TF_ES_READWRITE, TF_ES_ASYNC | TF_ES_READWRITE]
        );
    }

    #[test]
    fn error_after_callback_ran_propagates_without_retry() {
        let calls = std::cell::RefCell::new(Vec::new());
        let ran = std::cell::Cell::new(false);
        let err = request_with_sync_fallback(
            |flags| {
                calls.borrow_mut().push(flags);
                ran.set(true);
                Err(Error::from(E_FAIL)) // the session ran and FAILED
            },
            || ran.get(),
        );
        assert!(err.is_err());
        assert_eq!(&*calls.borrow(), &[TF_ES_SYNC | TF_ES_READWRITE]);
    }

    // #197 TOCTOU close decision table: the in-cookie re-verify passes ONLY
    // an exact match with the retained CommitSource output. A flipped
    // selection (the TOCTOU case), an unreadable range, and any trailing
    // divergence all abort — fail-closed, never replace unverified text.
    #[test]
    fn reconversion_verify_passes_only_an_exact_match() {
        assert!(reconversion_range_verified(Some("আমি"), "আমি"));
        // The host flipped the selection between Reconvert's read and the
        // session's granted cookie — the exact window #197 closes.
        assert!(!reconversion_range_verified(Some("পুরনো"), "আমি"));
        // Unreadable under the cookie (GetText failed): fail closed.
        assert!(!reconversion_range_verified(None, "আমি"));
        // Extra trailing text = different text, not the committed word.
        assert!(!reconversion_range_verified(Some("আমি।"), "আমি"));
    }
}

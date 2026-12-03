//! Linguistic-alternates half: `ITfFnGetLinguisticAlternates` behind the same
//! `ITfFunctionProvider` advised at Activate (#181). MS documents the
//! interface as the EITHER/OR alternative to `ITfFnSearchCandidateProvider`
//! (ctffunc.h:218-222) — we serve BOTH; the search sibling
//! (`search_provider.rs`) is answered first and stays byte-identical. The
//! interface itself has NO `QueryRange` method (only `GetAlternates`) — the
//! committed + in-flight range handling lives in the read session below:
//! the requested range's TEXT is the query, whether the range covers
//! committed document text or the in-flight composition (one context, one
//! read cookie serves both). Stateless lane: the SAME `search_candidates`
//! connection policy as the search provider (no new candidate source); the
//! returned list is the sibling's `CandidateList`. Logs carry query LENGTH,
//! never content (SampleIME ground truth).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use windows::core::{implement, ComObjectInner, Ref, Result, BSTR};
use windows::Win32::Foundation::E_INVALIDARG;
use windows::Win32::UI::TextServices::{
    ITfCandidateList, ITfEditSession, ITfEditSession_Impl, ITfFnGetLinguisticAlternates,
    ITfFnGetLinguisticAlternates_Impl, ITfFunction_Impl, ITfRange, TF_ES_READ, TF_ES_SYNC,
};

use avro_keyboard_parser::WordDb;

/// Longest range text fed to the lane (UTF-16 units). Phonetic queries are
/// short words; a longer selection cannot be a query — `search_candidates`'
/// charset gate returns an empty list for it either way, and the read is
/// clamped (never truncated into a panic) by the `pcch` contract.
const RANGE_TEXT_CCH: usize = 512;

/// The provider object (created fresh per `GetFunction`; stateless).
#[implement(ITfFnGetLinguisticAlternates)]
pub(crate) struct LinguisticAlternatesProvider {
    /// `TfClientId` captured at `GetFunction` time (the service's Activate
    /// id) — the read-only edit session below is requested under it. 0
    /// (pre-Activate) simply means every session request is refused → empty
    /// list, the same fail-open as a host-held lock.
    client_id: u32,
    /// Same connection policy as the search provider: opened once per
    /// provider handle, `WordDb::clone` shares the same (mutex-guarded)
    /// SQLite connection across queries — a perf-only change, since the
    /// bundled DB is immutable. Missing DB → empty list, never an error.
    db: Option<WordDb>,
}

impl LinguisticAlternatesProvider {
    pub(crate) fn new(client_id: u32, db_path: Option<PathBuf>) -> Self {
        let db = db_path.and_then(|p| WordDb::open(&p));
        Self { client_id, db }
    }

    pub(crate) fn interface(
        client_id: u32,
        db_path: Option<PathBuf>,
    ) -> ITfFnGetLinguisticAlternates {
        Self::new(client_id, db_path).into_object().to_interface()
    }

    /// The stateless lane (identical to `SearchCandidateProvider::lane`):
    /// reuse the provider's connection via a cheap Arc clone, engine
    /// candidates through `parser::search_candidates`. Missing DB / any
    /// failure → empty list (a miss must never error the host).
    fn lane(&self, query: &str) -> Vec<String> {
        match self.db.as_ref() {
            Some(db) => avro_keyboard_parser::search_candidates(query, db.clone()),
            None => Vec::new(),
        }
    }
}

impl ITfFunction_Impl for LinguisticAlternatesProvider_Impl {
    fn GetDisplayName(&self) -> Result<BSTR> {
        Ok(BSTR::from("Avro Keyboard alternates"))
    }
}

impl ITfFnGetLinguisticAlternates_Impl for LinguisticAlternatesProvider_Impl {
    fn GetAlternates(&self, prange: Ref<ITfRange>) -> Result<ITfCandidateList> {
        // Degenerate caller input (no range) is a programming error, like an
        // out-of-bounds GetCandidate index: E_INVALIDARG, not an empty list.
        let Some(range) = prange.cloned() else {
            crate::alog!("provider: GetAlternates with no range -> E_INVALIDARG");
            return Err(E_INVALIDARG.into());
        };
        // The requested range's text IS the query — committed document text
        // and the in-flight composition range live in the SAME context, so
        // one read session serves both. Unreadable → empty (fail-open).
        let query = read_range_text(self.client_id, &range).unwrap_or_default();
        let candidates = self.lane(&query);
        crate::alog!(
            "provider: GetAlternates len={} -> {} candidates",
            query.chars().count(),
            candidates.len()
        );
        Ok(crate::search_provider::CandidateList::interface(candidates))
    }
}

/// Read-only edit session body: read the text under the requested range
/// (`ITfRange::GetText` — the context itself carries no text reader).
/// Holds NO service state — no borrow spans a TSF COM call (AGENTS
/// panic-safety rule).
#[implement(ITfEditSession)]
struct ReadRangeSession {
    range: ITfRange,
    /// One-shot output; written at the END of DoEditSession (no COM call
    /// while the borrow is held) and read by the requester afterwards.
    out: Rc<RefCell<Option<String>>>,
}

impl ITfEditSession_Impl for ReadRangeSession_Impl {
    fn DoEditSession(&self, ec: u32) -> Result<()> {
        let mut got = None;
        let result: Result<()> = (|| {
            let mut buf = [0u16; RANGE_TEXT_CCH];
            let mut fetched = 0u32;
            // SAFETY: GetText on the caller's range inside the read lock granted for this cookie; the out buffer is a local sized RANGE_TEXT_CCH and the callee writes at most that many units (COM GetText contract).
            unsafe { self.range.GetText(ec, 0, &mut buf, &mut fetched)? };
            let len = (fetched as usize).min(buf.len());
            got = Some(String::from_utf16_lossy(&buf[..len]));
            Ok(())
        })();
        if let Err(e) = result {
            crate::alog!(
                "alternates: range read failed hr={:?} — empty list",
                e.code()
            );
        }
        *self.out.borrow_mut() = got;
        Ok(())
    }
}

/// Read the text under `range` through a `TF_ES_READ | TF_ES_SYNC` session —
/// the approved read-only discipline of the input-scope read: a refused
/// synchronous lock fails open with NO queued retry (a late read belongs to
/// the next query). `None` = unreadable → the caller serves an empty list.
fn read_range_text(client_id: u32, range: &ITfRange) -> Option<String> {
    // GetContext needs no edit cookie.
    // SAFETY: pointerless COM read on the caller's range; failure only means "no context" → fail open.
    let ctx = match unsafe { range.GetContext() } {
        Ok(ctx) => ctx,
        Err(e) => {
            crate::alog!(
                "alternates: range has no context hr={:?} — empty list",
                e.code()
            );
            return None;
        }
    };
    let out = Rc::new(RefCell::new(None));
    let session = ReadRangeSession {
        range: range.clone(),
        out: out.clone(),
    };
    let session: ITfEditSession = session.into_object().into_interface();
    // SAFETY: read-only session request on the live context with explicit TF_ES_READ|TF_ES_SYNC; no RefCell borrow spans the call (AGENTS panic-safety rule).
    let granted = unsafe { ctx.RequestEditSession(client_id, &session, TF_ES_READ | TF_ES_SYNC) };
    if let Err(e) = granted {
        crate::alog!(
            "alternates: edit session refused hr={:?} — empty list",
            e.code()
        );
    }
    let text = out.borrow().clone();
    crate::alog!(
        "alternates: read range len={} chars",
        text.as_deref().map_or(0, |t| t.chars().count())
    );
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::{ComObjectInner, BOOL, GUID, HRESULT, PWSTR};
    use windows::Win32::Foundation::{E_FAIL, E_NOTIMPL};
    use windows::Win32::System::Com::IDataObject;
    use windows::Win32::UI::TextServices::{
        IEnumTfContextViews, IEnumTfProperties, ITfCandidateList, ITfContext, ITfContextView,
        ITfContext_Impl, ITfDocumentMgr, ITfProperty, ITfRangeBackup, ITfRange_Impl,
        ITfReadOnlyProperty, TfAnchor, TfGravity, TfShiftDir, TF_CONTEXT_EDIT_CONTEXT_FLAGS,
        TF_HALTCOND, TF_SELECTION, TS_STATUS,
    };

    /// Hermetic temp DB (same seeding discipline as the sibling provider
    /// tests: values the real Database.db3 returns for the same inputs).
    fn temp_db_path(tables: &[(&str, &[&str])]) -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "avro_alternates_test_{}_{}.db3",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_file(&path);
        let conn = rusqlite::Connection::open(&path).unwrap();
        for (table, words) in tables {
            conn.execute_batch(&format!("CREATE TABLE \"{table}\" (Words TEXT);"))
                .unwrap();
            for w in *words {
                conn.execute(
                    &format!("INSERT INTO \"{table}\" (Words) VALUES (?1)"),
                    rusqlite::params![w],
                )
                .unwrap();
            }
        }
        drop(conn);
        path
    }

    /// Test double for the requested range: reports `text` under any cookie
    /// (committed and in-flight ranges differ only in what a host-backed
    /// range yields — the read path is identical) and hands out `context`,
    /// which the provider requests the read session on.
    #[implement(ITfRange)]
    struct FakeRange {
        text: String,
        context: ITfContext,
    }

    impl ITfRange_Impl for FakeRange_Impl {
        fn GetText(
            &self,
            _ec: u32,
            _dwflags: u32,
            pchtext: PWSTR,
            cchmax: u32,
            pcch: *mut u32,
        ) -> Result<()> {
            let units: Vec<u16> = self.text.encode_utf16().collect();
            let n = units.len().min(cchmax as usize);
            // SAFETY: writes at most cchmax UTF-16 units into the caller's buffer (the COM GetText contract — the provider sized the buffer cchmax); pcch is null-checked.
            unsafe {
                std::ptr::copy_nonoverlapping(units.as_ptr(), pchtext.0, n);
                if !pcch.is_null() {
                    *pcch = n as u32;
                }
            }
            Ok(())
        }

        fn GetContext(&self) -> Result<ITfContext> {
            Ok(self.context.clone())
        }

        // The remaining range-editing methods are never reached by a
        // read-only alternates query; E_NOTIMPL keeps the double honest.
        fn SetText(
            &self,
            _ec: u32,
            _dwflags: u32,
            _pchtext: &windows::core::PCWSTR,
            _cch: i32,
        ) -> Result<()> {
            Err(E_NOTIMPL.into())
        }
        fn GetFormattedText(&self, _ec: u32) -> Result<IDataObject> {
            Err(E_NOTIMPL.into())
        }
        fn GetEmbedded(
            &self,
            _ec: u32,
            _rguidservice: *const GUID,
            _riid: *const GUID,
        ) -> Result<windows::core::IUnknown> {
            Err(E_NOTIMPL.into())
        }
        fn InsertEmbedded(
            &self,
            _ec: u32,
            _dwflags: u32,
            _pdataobject: Ref<IDataObject>,
        ) -> Result<()> {
            Err(E_NOTIMPL.into())
        }
        fn ShiftStart(
            &self,
            _ec: u32,
            _cchreq: i32,
            _pcch: *mut i32,
            _phalt: *const TF_HALTCOND,
        ) -> Result<()> {
            Err(E_NOTIMPL.into())
        }
        fn ShiftEnd(
            &self,
            _ec: u32,
            _cchreq: i32,
            _pcch: *mut i32,
            _phalt: *const TF_HALTCOND,
        ) -> Result<()> {
            Err(E_NOTIMPL.into())
        }
        fn ShiftStartToRange(
            &self,
            _ec: u32,
            _prange: Ref<ITfRange>,
            _apos: TfAnchor,
        ) -> Result<()> {
            Err(E_NOTIMPL.into())
        }
        fn ShiftEndToRange(&self, _ec: u32, _prange: Ref<ITfRange>, _apos: TfAnchor) -> Result<()> {
            Err(E_NOTIMPL.into())
        }
        fn ShiftStartRegion(&self, _ec: u32, _dir: TfShiftDir) -> Result<BOOL> {
            Err(E_NOTIMPL.into())
        }
        fn ShiftEndRegion(&self, _ec: u32, _dir: TfShiftDir) -> Result<BOOL> {
            Err(E_NOTIMPL.into())
        }
        fn IsEmpty(&self, _ec: u32) -> Result<BOOL> {
            Err(E_NOTIMPL.into())
        }
        fn Collapse(&self, _ec: u32, _apos: TfAnchor) -> Result<()> {
            Err(E_NOTIMPL.into())
        }
        fn IsEqualStart(&self, _ec: u32, _pwith: Ref<ITfRange>, _apos: TfAnchor) -> Result<BOOL> {
            Err(E_NOTIMPL.into())
        }
        fn IsEqualEnd(&self, _ec: u32, _pwith: Ref<ITfRange>, _apos: TfAnchor) -> Result<BOOL> {
            Err(E_NOTIMPL.into())
        }
        fn CompareStart(&self, _ec: u32, _pwith: Ref<ITfRange>, _apos: TfAnchor) -> Result<i32> {
            Err(E_NOTIMPL.into())
        }
        fn CompareEnd(&self, _ec: u32, _pwith: Ref<ITfRange>, _apos: TfAnchor) -> Result<i32> {
            Err(E_NOTIMPL.into())
        }
        fn AdjustForInsert(&self, _ec: u32, _cchinsert: u32) -> Result<BOOL> {
            Err(E_NOTIMPL.into())
        }
        fn GetGravity(&self, _pgstart: *mut TfGravity, _pgend: *mut TfGravity) -> Result<()> {
            Err(E_NOTIMPL.into())
        }
        fn SetGravity(&self, _ec: u32, _gstart: TfGravity, _gend: TfGravity) -> Result<()> {
            Err(E_NOTIMPL.into())
        }
        fn Clone(&self) -> Result<ITfRange> {
            Err(E_NOTIMPL.into())
        }
    }

    /// Test double for the range's context: grants the read lock by running
    /// the session body INLINE with a fabricated cookie (exactly what a
    /// successful `TF_ES_READ | TF_ES_SYNC` request does), or refuses it
    /// outright (`refuse`) — the host-held-lock case the fail-open path
    /// exists for.
    #[implement(ITfContext)]
    struct FakeContext {
        refuse: bool,
    }

    impl ITfContext_Impl for FakeContext_Impl {
        fn RequestEditSession(
            &self,
            _tid: u32,
            pes: Ref<ITfEditSession>,
            _dwflags: TF_CONTEXT_EDIT_CONTEXT_FLAGS,
        ) -> Result<HRESULT> {
            if self.refuse {
                return Err(E_FAIL.into()); // synchronous lock refused (outer HRESULT)
            }
            let Some(session) = pes.as_ref() else {
                return Err(E_FAIL.into());
            };
            // SAFETY: the granted session body runs inline under the fabricated cookie, mirroring the synchronous grant.
            let session_hr = unsafe { session.DoEditSession(1) };
            // Real MSCTF reports request acceptance in the OUTER HRESULT and
            // carries the session's own HRESULT separately; the double
            // mirrors that split.
            Ok(match session_hr {
                Ok(()) => HRESULT(0),
                Err(e) => e.code(),
            })
        }

        // The remaining context methods are never reached by a read-only
        // alternates query; E_NOTIMPL keeps the double honest.
        fn InWriteSession(&self, _tid: u32) -> Result<BOOL> {
            Err(E_NOTIMPL.into())
        }
        fn GetSelection(
            &self,
            _ec: u32,
            _ulindex: u32,
            _ulcount: u32,
            _pselection: *mut TF_SELECTION,
            _pcfetched: *mut u32,
        ) -> Result<()> {
            Err(E_NOTIMPL.into())
        }
        fn SetSelection(
            &self,
            _ec: u32,
            _ulcount: u32,
            _pselection: *const TF_SELECTION,
        ) -> Result<()> {
            Err(E_NOTIMPL.into())
        }
        fn GetStart(&self, _ec: u32) -> Result<ITfRange> {
            Err(E_NOTIMPL.into())
        }
        fn GetEnd(&self, _ec: u32) -> Result<ITfRange> {
            Err(E_NOTIMPL.into())
        }
        fn GetActiveView(&self) -> Result<ITfContextView> {
            Err(E_NOTIMPL.into())
        }
        fn EnumViews(&self) -> Result<IEnumTfContextViews> {
            Err(E_NOTIMPL.into())
        }
        fn GetStatus(&self) -> Result<TS_STATUS> {
            Err(E_NOTIMPL.into())
        }
        fn GetProperty(&self, _guidprop: *const GUID) -> Result<ITfProperty> {
            Err(E_NOTIMPL.into())
        }
        fn GetAppProperty(&self, _guidprop: *const GUID) -> Result<ITfReadOnlyProperty> {
            Err(E_NOTIMPL.into())
        }
        fn TrackProperties(
            &self,
            _prgprop: *const *const GUID,
            _cprop: u32,
            _prgappprop: *const *const GUID,
            _cappprop: u32,
        ) -> Result<ITfReadOnlyProperty> {
            Err(E_NOTIMPL.into())
        }
        fn EnumProperties(&self) -> Result<IEnumTfProperties> {
            Err(E_NOTIMPL.into())
        }
        fn GetDocumentMgr(&self) -> Result<ITfDocumentMgr> {
            Err(E_NOTIMPL.into())
        }
        fn CreateRangeBackup(&self, _ec: u32, _prange: Ref<ITfRange>) -> Result<ITfRangeBackup> {
            Err(E_NOTIMPL.into())
        }
    }

    /// Build the provider + an 'ami'-derived selection (the failing-test
    /// sketch: GetAlternates over a range whose text is "ami").
    fn ami_selection(refuse: bool) -> (ITfFnGetLinguisticAlternates, ITfRange) {
        let ctx: ITfContext = FakeContext { refuse }.into_object().into_interface();
        let range: ITfRange = FakeRange {
            text: "ami".to_string(),
            context: ctx,
        }
        .into_object()
        .into_interface();
        let provider =
            LinguisticAlternatesProvider::interface(0, Some(temp_db_path(&[("A", &["আমি"])])));
        (provider, range)
    }

    /// THE #181 sketch: GetAlternates over an 'ami'-derived selection must
    /// return a non-empty alternates list (the current candidate list for
    /// the requested range, through the sibling's CandidateList).
    #[test]
    fn getalternates_serves_engine_candidates_for_range_text() {
        let (provider, range) = ami_selection(false);
        unsafe {
            let list: ITfCandidateList = provider.GetAlternates(Some(&range)).unwrap();
            assert_eq!(list.GetCandidateNum().unwrap(), 1);
            assert_eq!(list.GetCandidate(0).unwrap().GetString().unwrap(), "আমি");
        }
    }

    /// A committed-text range behaves identically to an in-flight one: the
    /// query is the range's text either way (same context, same read cookie).
    #[test]
    fn getalternates_reads_committed_text_like_in_flight() {
        let (provider, range) = ami_selection(false);
        // The double cannot distinguish committed vs in-flight — pin that
        // the SAME call shape serves the same range twice (idempotent read).
        unsafe {
            let first = provider.GetAlternates(Some(&range)).unwrap();
            let second = provider.GetAlternates(Some(&range)).unwrap();
            assert_eq!(
                first.GetCandidateNum().unwrap(),
                second.GetCandidateNum().unwrap()
            );
        }
    }

    /// Degenerate caller input: no range at all → E_INVALIDARG (the family
    /// contract of `CandidateList::GetCandidate` OOB), never a panic.
    #[test]
    fn getalternates_none_range_is_invalid_arg() {
        let provider = LinguisticAlternatesProvider::interface(0, None);
        unsafe {
            assert_eq!(
                provider.GetAlternates(None).unwrap_err().code(),
                E_INVALIDARG
            );
        }
    }

    /// Host-held lock (synchronous read session refused) → empty list,
    /// never an error — the fail-open posture of the input-scope read.
    #[test]
    fn getalternates_refused_read_session_fails_open_with_empty_list() {
        let (provider, range) = ami_selection(true);
        unsafe {
            let list: ITfCandidateList = provider.GetAlternates(Some(&range)).unwrap();
            assert_eq!(list.GetCandidateNum().unwrap(), 0);
        }
    }

    /// Missing DB (the parser-crate loud-skip situation mirrored for the
    /// DLL): the lane answers empty, GetAlternates still S_OKs.
    #[test]
    fn getalternates_without_db_is_empty_not_error() {
        let provider = LinguisticAlternatesProvider::interface(0, None);
        let ctx: ITfContext = FakeContext { refuse: false }.into_object().into_interface();
        let range: ITfRange = FakeRange {
            text: "ami".to_string(),
            context: ctx,
        }
        .into_object()
        .into_interface();
        unsafe {
            let list: ITfCandidateList = provider.GetAlternates(Some(&range)).unwrap();
            assert_eq!(list.GetCandidateNum().unwrap(), 0);
        }
    }

    /// Charset-gated range text (non-query characters) → empty list, never
    /// an error (mirrors the sibling's charset-gate assertion).
    #[test]
    fn getalternates_charset_gated_range_text_is_empty_list() {
        let provider =
            LinguisticAlternatesProvider::interface(0, Some(temp_db_path(&[("A", &["আমি"])])));
        let ctx: ITfContext = FakeContext { refuse: false }.into_object().into_interface();
        let range: ITfRange = FakeRange {
            text: "ami!".to_string(),
            context: ctx,
        }
        .into_object()
        .into_interface();
        unsafe {
            let list: ITfCandidateList = provider.GetAlternates(Some(&range)).unwrap();
            assert_eq!(list.GetCandidateNum().unwrap(), 0);
        }
    }

    /// Empty range (empty selection) → empty list, never an error.
    #[test]
    fn getalternates_empty_range_text_is_empty_list() {
        let provider =
            LinguisticAlternatesProvider::interface(0, Some(temp_db_path(&[("A", &["আমি"])])));
        let ctx: ITfContext = FakeContext { refuse: false }.into_object().into_interface();
        let range: ITfRange = FakeRange {
            text: String::new(),
            context: ctx,
        }
        .into_object()
        .into_interface();
        unsafe {
            let list: ITfCandidateList = provider.GetAlternates(Some(&range)).unwrap();
            assert_eq!(list.GetCandidateNum().unwrap(), 0);
        }
    }
}

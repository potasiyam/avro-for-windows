//! Input-scope awareness (#133 fix 3, Ruling A=c + B): read
//! `GUID_PROP_INPUTSCOPE` on the focused range and suppress composition
//! ONLY when the scope set contains `IS_PASSWORD` — the same fail-safe
//! posture the shipped SECUREMODE path takes. Unknown/unreadable/
//! `IS_ENUMSTRING` scope sets FAIL OPEN (never break typing). Every other
//! scope is read-and-logged as Phase-B baseline data, together with the
//! `TF_STATUS.dwStaticFlags` debug read (Ruling B: the `TF_SS_TKB*`
//! behavior branches defer to the hardware session).

use std::cell::RefCell;
use std::rc::Rc;

use windows::core::{implement, ComObjectInner, Interface};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Variant::{VARIANT, VT_UNKNOWN};
use windows::Win32::UI::TextServices::{
    ITfContext, ITfEditSession, ITfEditSession_Impl, ITfInputScope, InputScope,
    GUID_PROP_INPUTSCOPE, IS_PASSWORD, TF_DEFAULT_SELECTION, TF_ES_READ, TF_ES_SYNC, TF_SELECTION,
    TF_SS_TKBAUTOCORRECTENABLE, TF_SS_TKBPREDICTIONENABLE, TF_SS_TRANSITORY,
};

/// Ruling A=c decision (pure, pinned by tests): suppress composition only
/// when the scope set contains `IS_PASSWORD`. A password field must never
/// receive composed Bangla — fail-safe wins over the OPENCLOSE open state
/// (the gate-level check runs only where the OPENCLOSE veto already
/// passed). Unknown/unreadable/`IS_ENUMSTRING` sets fail open by
/// construction: only an exact `IS_PASSWORD` member suppresses.
pub(crate) fn suppresses(scopes: &[InputScope]) -> bool {
    scopes.iter().any(|s| s.0 == IS_PASSWORD.0)
}

/// Extract the `InputScope` array from a `GUID_PROP_INPUTSCOPE` property
/// value: VT_UNKNOWN carrying an `ITfInputScope` whose `GetInputScopes`
/// yields a CoTaskMem-allocated array (freed here on every path). `None`
/// — fail open — for any other shape: unset (VT_EMPTY) property, a
/// different interface, or an empty scope list.
fn scopes_from_variant(v: &VARIANT) -> Option<Vec<InputScope>> {
    // SAFETY: VARIANT union read — the vt tag is checked (VT_UNKNOWN) before the punkVal member is read; the Option is CLONED through addr_of! (AddRef), never moved out of the union, keeping the interface alive past the VARIANT's own lifetime.
    let unk = unsafe {
        if v.Anonymous.Anonymous.vt == VT_UNKNOWN {
            let p = std::ptr::addr_of!(v.Anonymous.Anonymous.Anonymous.punkVal);
            let r: &Option<windows::core::IUnknown> = &*p;
            r.clone()
        } else {
            None
        }
    };
    let unk = unk?;
    let scope: ITfInputScope = unk.cast().ok()?;
    let mut raw: *mut InputScope = std::ptr::null_mut();
    let mut count = 0u32;
    // SAFETY: COM call on the interface obtained above; out-params are locals; the returned array is CoTaskMem-allocated and freed below on every path.
    unsafe {
        scope.GetInputScopes(&mut raw, &mut count).ok()?;
        if raw.is_null() || count == 0 {
            CoTaskMemFree(Some(raw.cast::<core::ffi::c_void>()));
            return None;
        }
        let out = std::slice::from_raw_parts(raw, count as usize).to_vec();
        CoTaskMemFree(Some(raw.cast::<core::ffi::c_void>()));
        Some(out)
    }
}

/// What one focused-range read produced: the scope set (`None` = unreadable
/// — fail open / no baseline data this keystroke). The `dwStaticFlags`
/// debug read is logged inside [`read_focused`]; no branch consumes it
/// until the Phase-B hardware session (Ruling B).
pub(crate) type ScopeRead = Option<Vec<InputScope>>;

/// Read-only edit session body: the focused range (selection) + the
/// `GUID_PROP_INPUTSCOPE` app property on it. Holds NO service state — it
/// runs re-entrantly inside the key sink's `RequestEditSession`, so the
/// panic-safety rule (no borrows across TSF calls) holds by construction.
#[implement(ITfEditSession)]
struct ReadScopeSession {
    context: ITfContext,
    /// One-shot output; written at the END of DoEditSession (no COM call
    /// while the borrow is held) and read by the requester afterwards.
    out: Rc<RefCell<Option<Vec<InputScope>>>>,
}

impl ITfEditSession_Impl for ReadScopeSession_Impl {
    fn DoEditSession(&self, ec: u32) -> windows::core::Result<()> {
        let mut got = None;
        let result: windows::core::Result<()> = (|| {
            let ctx = &self.context;
            let mut sel = [TF_SELECTION::default(); 1];
            let mut fetched = 0u32;
            // SAFETY: read-only GetSelection inside the read lock granted for this cookie; out-arrays are locals.
            unsafe { ctx.GetSelection(ec, TF_DEFAULT_SELECTION, &mut sel, &mut fetched)? };
            // MSDN: release TF_SELECTION.range. Taking it out of ManuallyDrop
            // lets the drop release the COM reference instead of leaking it.
            let range = unsafe { std::mem::ManuallyDrop::take(&mut sel[0].range) };
            if fetched == 0 {
                return Ok(()); // no focused range — None = fail open
            }
            let Some(range) = range else {
                return Ok(());
            };
            // SAFETY: GetAppProperty on the live context returns the app-owned property object; read-only.
            let prop = unsafe { ctx.GetAppProperty(&GUID_PROP_INPUTSCOPE)? };
            // SAFETY: property value fetch on the focused range within the same read-locked session; the returned VARIANT owns its content.
            let var = unsafe { prop.GetValue(ec, &range)? };
            got = scopes_from_variant(&var);
            Ok(())
        })();
        if let Err(e) = result {
            crate::alog!(
                "input scope: property read failed hr={:?} — fail open",
                e.code()
            );
        }
        *self.out.borrow_mut() = got;
        Ok(())
    }
}

/// Read the focused range's input scope + the document's `dwStaticFlags`
/// (Ruling B debug read) and LOG both — every read is logged so Phase-B
/// baseline data accrues per keystroke. The edit session is read-only
/// (`TF_ES_READ | TF_ES_SYNC`); a refused synchronous lock fails open
/// with NO queued retry — the decision belongs to THIS keystroke.
pub(crate) fn read_focused(client_id: u32, ctx: &ITfContext) -> ScopeRead {
    // Ruling B: dwStaticFlags needs no edit cookie — read + log alongside.
    let flags: Option<u32> =
        // SAFETY: pointerless read-only context status query; out is a local.
        unsafe { ctx.GetStatus().ok().map(|s| s.dwStaticFlags) };
    crate::alog!(
        "input scope: dwStaticFlags=0x{:08X} transitory={} tkb_autocorrect={} tkb_prediction={}",
        flags.unwrap_or(0),
        flags.is_some_and(|f| f & TF_SS_TRANSITORY != 0),
        flags.is_some_and(|f| f & TF_SS_TKBAUTOCORRECTENABLE != 0),
        flags.is_some_and(|f| f & TF_SS_TKBPREDICTIONENABLE != 0),
    );
    let out = Rc::new(RefCell::new(None));
    let session = ReadScopeSession {
        context: ctx.clone(),
        out: out.clone(),
    };
    let session: ITfEditSession = session.into_object().into_interface();
    // SAFETY: read-only session request on the live context with explicit TF_ES_READ|TF_ES_SYNC; no RefCell borrow spans the call (AGENTS panic-safety rule).
    let granted = unsafe { ctx.RequestEditSession(client_id, &session, TF_ES_READ | TF_ES_SYNC) };
    match granted {
        Ok(_) if out.borrow().is_none() => {
            crate::alog!("input scope: unreadable on the focused range — fail open");
        }
        Ok(_) => {}
        Err(e) => crate::alog!(
            "input scope: edit session refused hr={:?} — fail open",
            e.code()
        ),
    }
    let scopes = out.borrow().clone();
    let list = scopes
        .as_ref()
        .map(|s| {
            s.iter()
                .map(|v| v.0.to_string())
                .collect::<Vec<_>>()
                .join(",")
        })
        .unwrap_or_default();
    let suppress = scopes.as_deref().is_some_and(suppresses);
    crate::alog!(
        "input scope: scopes=[{}] count={} suppress={}",
        list,
        scopes.as_ref().map_or(0, Vec::len),
        suppress
    );
    scopes
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::CoTaskMemAlloc;
    use windows::Win32::System::Variant::{VARIANT_0, VARIANT_0_0, VARIANT_0_0_0};
    use windows::Win32::UI::TextServices::{
        ITfInputScope_Impl, IS_DEFAULT, IS_ENUMSTRING, IS_SEARCH, IS_URL,
    };

    /// The failing-first test (Ruling A=c): a password scope suppresses,
    /// every other scope fails open.
    #[test]
    fn password_scope_suppresses_and_normal_scope_does_not() {
        assert!(suppresses(&[IS_PASSWORD]));
        // Any position in a mixed set.
        assert!(suppresses(&[IS_DEFAULT, IS_PASSWORD]));
        assert!(suppresses(&[IS_PASSWORD, IS_DEFAULT]));
        // Normal scopes never suppress (read-and-log baseline data only).
        assert!(!suppresses(&[IS_DEFAULT]));
        assert!(!suppresses(&[IS_URL]));
        assert!(!suppresses(&[IS_SEARCH]));
        // Fail-open standing rule: empty/unreadable set, dynamic enum.
        assert!(!suppresses(&[]));
        assert!(!suppresses(&[IS_ENUMSTRING]));
    }

    /// SDK contract pin (same discipline as `thread_flags_formatter`):
    /// expectations are the SDK enum VALUES, not our output.
    #[test]
    fn scope_constants_match_the_sdk() {
        assert_eq!(IS_PASSWORD.0, 31);
        assert_eq!(IS_DEFAULT.0, 0);
        assert_eq!(IS_URL.0, 1);
        assert_eq!(IS_SEARCH.0, 50);
        assert_eq!(IS_ENUMSTRING.0, -5);
    }

    /// Test double for the property value: `GetInputScopes` hands out a
    /// CoTaskMem-allocated array exactly like a host-backed scope would
    /// (the caller frees it with CoTaskMemFree).
    #[implement(ITfInputScope)]
    struct FakeScope {
        scopes: Vec<InputScope>,
    }

    impl ITfInputScope_Impl for FakeScope_Impl {
        fn GetInputScopes(
            &self,
            pprginputscopes: *mut *mut InputScope,
            pccount: *mut u32,
        ) -> windows::core::Result<()> {
            let len = self.scopes.len();
            let bytes = len * std::mem::size_of::<InputScope>();
            // SAFETY: CoTaskMemAlloc/CoTaskMemFree pair — the array handed out through the COM contract is allocated by the same allocator the caller frees with; the copy happens before any use.
            unsafe {
                let raw = CoTaskMemAlloc(bytes).cast::<InputScope>();
                if raw.is_null() {
                    return Err(windows::core::Error::from(windows::core::HRESULT(-1)));
                }
                if len > 0 {
                    std::ptr::copy_nonoverlapping(self.scopes.as_ptr(), raw, len);
                }
                *pprginputscopes = raw;
                *pccount = len as u32;
            }
            Ok(())
        }

        fn GetPhrase(
            &self,
            _ppbstrphrases: *mut *mut windows::core::BSTR,
            _pccount: *mut u32,
        ) -> windows::core::Result<()> {
            Err(windows::core::Error::from(windows::core::HRESULT(-1)))
        }

        fn GetRegularExpression(&self) -> windows::core::Result<windows::core::BSTR> {
            Err(windows::core::Error::from(windows::core::HRESULT(-1)))
        }

        fn GetSRGS(&self) -> windows::core::Result<windows::core::BSTR> {
            Err(windows::core::Error::from(windows::core::HRESULT(-1)))
        }

        fn GetXML(&self) -> windows::core::Result<windows::core::BSTR> {
            Err(windows::core::Error::from(windows::core::HRESULT(-1)))
        }
    }

    /// A VT_UNKNOWN VARIANT carrying the double (the shape
    /// `ITfReadOnlyProperty::GetValue` returns for `GUID_PROP_INPUTSCOPE`).
    /// The whole VARIANT_0 union is written in one ptr::write (the zeroed
    /// variant has nothing to drop): nested writes through the
    /// `ManuallyDrop` payload are not auto-dispatched on union fields.
    fn variant_unknown(unk: windows::core::IUnknown) -> VARIANT {
        let payload = VARIANT_0_0 {
            vt: VT_UNKNOWN,
            wReserved1: 0,
            wReserved2: 0,
            wReserved3: 0,
            Anonymous: VARIANT_0_0_0 {
                punkVal: std::mem::ManuallyDrop::new(Some(unk)),
            },
        };
        let mut v = VARIANT::default();
        // SAFETY: overwrites the zeroed ManuallyDrop payload whole (no old value to drop); the written VARIANT_0_0_0 union is constructed with exactly one field per the union rules.
        unsafe {
            std::ptr::addr_of_mut!(v.Anonymous).write(VARIANT_0 {
                Anonymous: std::mem::ManuallyDrop::new(payload),
            });
        }
        v
    }

    #[test]
    fn scopes_from_variant_extracts_the_scope_array() {
        let fake = FakeScope {
            scopes: vec![IS_DEFAULT, IS_PASSWORD],
        };
        let scope: ITfInputScope = fake.into_object().into_interface();
        let unk: windows::core::IUnknown = scope.cast().unwrap();
        let got = scopes_from_variant(&variant_unknown(unk)).unwrap();
        assert_eq!(
            got.iter().map(|s| s.0).collect::<Vec<_>>(),
            vec![IS_DEFAULT.0, IS_PASSWORD.0]
        );
    }

    #[test]
    fn scopes_from_variant_fails_open_on_other_shapes() {
        // VT_EMPTY (unset property) -> None = fail open.
        assert!(scopes_from_variant(&VARIANT::default()).is_none());
    }
}

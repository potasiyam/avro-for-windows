//! UILess candidate UI — the search-box path for hosts that draw the
//! candidate list themselves: `pbShow == FALSE` means the HOST renders from
//! this element's data, `pbShow == TRUE` means show our own window (we end
//! the element and use our HWND). Thin live view over the engine; no data
//! duplication, no borrow held across a COM call. (This is the path packaged
//! hosts like SearchHost consume — they load the DLL only when its path DACL
//! grants ALL APPLICATION PACKAGES.)

use windows::core::{implement, ComObjectInner, Result, BOOL};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::TextServices::{
    ITfCandidateListUIElement, ITfCandidateListUIElementBehavior,
    ITfCandidateListUIElementBehavior_Impl, ITfCandidateListUIElement_Impl,
    ITfIntegratableCandidateListUIElement, ITfIntegratableCandidateListUIElement_Impl,
    ITfUIElement, ITfUIElement_Impl, TfIntegratableCandidateListSelectionStyle,
    GUID_INTEGRATIONSTYLE_SEARCHBOX, STYLE_ACTIVE_SELECTION, TF_CLUIE_COUNT, TF_CLUIE_CURRENTPAGE,
    TF_CLUIE_DOCUMENTMGR, TF_CLUIE_SELECTION, TF_CLUIE_STRING,
};

use crate::service::TextService_Impl;

/// VK codes the integration-style element handles (deferred to the same
/// engine paths as the key sink; see `TextService::uiless_navigate`).
const VK_ESCAPE: u32 = 0x1B;
const VK_RETURN: u32 = 0x0D;
const VK_UP: u32 = 0x26;
const VK_DOWN: u32 = 0x28;

/// Stable GUID identifying our candidate UI element (invented, fixed).
pub(crate) const CANDIDATE_UIELEMENT_GUID: windows::core::GUID =
    windows::core::GUID::from_u128(0x51c2f9a0_3d47_4b8a_9e6f_08d2c7a41b53);

/// TF_CLUIE_* update flags — crate-bound values (msctf.h):
/// DOCUMENTMGR(1) | COUNT(2) | SELECTION(4) | STRING(8) | CURRENTPAGE(32).

#[implement(
    ITfUIElement,
    ITfCandidateListUIElement,
    ITfCandidateListUIElementBehavior,
    ITfIntegratableCandidateListUIElement
)]
pub(crate) struct CandidateUIElement {
    /// Owning service — VALID because `keep_alive` (below) holds a strong
    /// COM ref for exactly this element's lifetime; the host may keep the
    /// ELEMENT alive beyond our own `uielement` handle.
    svc: *const TextService_Impl,
    /// Strong ref keeping `svc` valid.
    #[allow(dead_code)]
    keep_alive: windows::core::IUnknown,
    /// Host "show" state (host-rendered candidates stay "shown" while the
    /// element is active).
    shown: std::cell::Cell<bool>,
    /// The host requested an integration style and we accepted: the shell
    /// renders the list in-panel and drives selection via `OnKeyDown`.
    integrated: std::cell::Cell<bool>,
}

impl CandidateUIElement {
    pub(crate) fn new(svc: *const TextService_Impl, keep_alive: windows::core::IUnknown) -> Self {
        Self {
            svc,
            keep_alive,
            shown: std::cell::Cell::new(true),
            integrated: std::cell::Cell::new(false),
        }
    }
}

/// Owns the element object AND hands out interface pointers: the service
/// keeps this alive while UILess is active (the manager holds its own ref).
pub(crate) struct CandidateUIElementHandle {
    obj: windows::core::ComObject<CandidateUIElement>,
}

impl CandidateUIElementHandle {
    pub(crate) fn new(element: CandidateUIElement) -> Self {
        Self {
            obj: element.into_object(),
        }
    }

    pub(crate) fn interface(&self) -> ITfUIElement {
        self.obj.to_interface::<ITfUIElement>()
    }
}

impl ITfUIElement_Impl for CandidateUIElement_Impl {
    fn GetDescription(&self) -> Result<windows::core::BSTR> {
        Ok(windows::core::BSTR::from("Avro Keyboard candidates"))
    }

    fn GetGUID(&self) -> Result<windows::core::GUID> {
        Ok(CANDIDATE_UIELEMENT_GUID)
    }

    fn Show(&self, show: BOOL) -> Result<()> {
        self.shown.set(show.as_bool());
        Ok(())
    }

    fn IsShown(&self) -> Result<BOOL> {
        Ok(BOOL(self.shown.get() as i32))
    }
}

impl ITfCandidateListUIElement_Impl for CandidateUIElement_Impl {
    fn GetUpdatedFlags(&self) -> Result<u32> {
        Ok(TF_CLUIE_COUNT
            | TF_CLUIE_SELECTION
            | TF_CLUIE_STRING
            | TF_CLUIE_CURRENTPAGE
            | TF_CLUIE_DOCUMENTMGR)
    }

    fn GetDocumentMgr(&self) -> Result<windows::Win32::UI::TextServices::ITfDocumentMgr> {
        // SAFETY: `svc` points at the TextService_Impl that created this child object; the child is kept alive by the service's IUnknown hold and TSF invokes it only on the service's apartment thread while that pointer is valid (see the constructor that received it).
        let svc = unsafe { &*self.svc };
        svc.last_document_mgr()
            .ok_or_else(|| windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL))
    }

    fn GetCount(&self) -> Result<u32> {
        // SAFETY: `svc` points at the TextService_Impl that created this child object; the child is kept alive by the service's IUnknown hold and TSF invokes it only on the service's apartment thread while that pointer is valid (see the constructor that received it).
        let svc = unsafe { &*self.svc };
        let engine = svc.engine.borrow();
        Ok(engine.last_candidates().len() as u32)
    }

    fn GetSelection(&self) -> Result<u32> {
        // SAFETY: `svc` points at the TextService_Impl that created this child object; the child is kept alive by the service's IUnknown hold and TSF invokes it only on the service's apartment thread while that pointer is valid (see the constructor that received it).
        let svc = unsafe { &*self.svc };
        let engine = svc.engine.borrow();
        Ok(engine.selected_index().unwrap_or(0) as u32)
    }

    fn GetString(&self, uindex: u32) -> Result<windows::core::BSTR> {
        // SAFETY: `svc` points at the TextService_Impl that created this child object; the child is kept alive by the service's IUnknown hold and TSF invokes it only on the service's apartment thread while that pointer is valid (see the constructor that received it).
        let svc = unsafe { &*self.svc };
        let engine = svc.engine.borrow();
        match engine.last_candidates().get(uindex as usize) {
            Some(s) => Ok(windows::core::BSTR::from(s)),
            None => Err(windows::core::Error::from_hresult(
                windows::Win32::Foundation::E_INVALIDARG,
            )),
        }
    }

    fn GetPageIndex(&self, pindex: *mut u32, usize_: u32, pupagecnt: *mut u32) -> Result<()> {
        // Single page containing every candidate (classic Avro behavior).
        // SAFETY: out-pointers null-checked before each write (single-page contract: index 0, count 1).
        unsafe {
            if !pindex.is_null() && usize_ > 0 {
                *pindex = 0;
            }
            if !pupagecnt.is_null() {
                *pupagecnt = 1;
            }
        }
        Ok(())
    }

    fn SetPageIndex(&self, _pindex: *const u32, _upagecnt: u32) -> Result<()> {
        Ok(()) // single-page by construction
    }

    fn GetCurrentPage(&self) -> Result<u32> {
        Ok(0)
    }
}

impl ITfCandidateListUIElementBehavior_Impl for CandidateUIElement_Impl {
    fn SetSelection(&self, nindex: u32) -> Result<()> {
        crate::alog!("uiless: SetSelection({nindex})");
        // Same path as a click on our own window.
        // SAFETY: `svc` points at the TextService_Impl that created this child object; the child is kept alive by the service's IUnknown hold and TSF invokes it only on the service's apartment thread while that pointer is valid (see the constructor that received it).
        let svc = unsafe { &*self.svc };
        svc.on_candidate_clicked_uiless(nindex as usize);
        Ok(())
    }

    fn Finalize(&self) -> Result<()> {
        crate::alog!("uiless: Finalize");
        // Commit the current selection (never lose the word).
        // SAFETY: `svc` points at the TextService_Impl that created this child object; the child is kept alive by the service's IUnknown hold and TSF invokes it only on the service's apartment thread while that pointer is valid (see the constructor that received it).
        let svc = unsafe { &*self.svc };
        svc.finalize_uiless(true);
        Ok(())
    }

    fn Abort(&self) -> Result<()> {
        crate::alog!("uiless: Abort");
        // Avro semantics: ESC commits-and-stays — keep the word.
        // SAFETY: `svc` points at the TextService_Impl that created this child object; the child is kept alive by the service's IUnknown hold and TSF invokes it only on the service's apartment thread while that pointer is valid (see the constructor that received it).
        let svc = unsafe { &*self.svc };
        svc.finalize_uiless(true);
        Ok(())
    }
}

/// The shell-host integration surface: implementing this makes hosts answer
/// `BeginUIElement` with `pbShow == FALSE` and render the candidate list
/// themselves (in-panel), driving selection through `OnKeyDown` instead of
/// the key sink. Pattern: weasel `CandidateList.cpp`, DIME/SampleIME.
#[allow(non_snake_case)]
impl ITfIntegratableCandidateListUIElement_Impl for CandidateUIElement_Impl {
    fn SetIntegrationStyle(&self, guidintegrationstyle: &windows::core::GUID) -> Result<()> {
        crate::alog!(
            "uiless: SetIntegrationStyle searchbox={}",
            *guidintegrationstyle == GUID_INTEGRATIONSTYLE_SEARCHBOX
        );
        // Record on the service: this is the host's PROMISE to drive
        // selection through OnKeyDown - it's what arms the key-sink yield.
        self.integrated.set(true);
        // SAFETY: `svc` points at the TextService_Impl that created this child object; the child is kept alive by the service's IUnknown hold and TSF invokes it only on the service's apartment thread while that pointer is valid (see the constructor that received it).
        let svc = unsafe { &*self.svc };
        svc.set_integrated_style(true);
        Ok(())
    }

    fn GetSelectionStyle(&self) -> Result<TfIntegratableCandidateListSelectionStyle> {
        // Arrows move the highlighted row (classic Avro selection model).
        Ok(STYLE_ACTIVE_SELECTION)
    }

    fn OnKeyDown(&self, wparam: WPARAM, _lparam: LPARAM) -> Result<BOOL> {
        let vk = wparam.0 as u32;
        // SAFETY: `svc` points at the TextService_Impl that created this child object; the child is kept alive by the service's IUnknown hold and TSF invokes it only on the service's apartment thread while that pointer is valid (see the constructor that received it).
        let svc = unsafe { &*self.svc };
        let eaten = match vk {
            VK_UP => {
                crate::alog!("uiless: OnKeyDown VK_UP");
                svc.uiless_navigate(false);
                true
            }
            VK_DOWN => {
                crate::alog!("uiless: OnKeyDown VK_DOWN");
                svc.uiless_navigate(true);
                true
            }
            VK_RETURN => {
                crate::alog!("uiless: OnKeyDown VK_RETURN");
                // #132: compute bools first, drop the borrow, then act —
                // dismiss_predictions borrows the engine mutably.
                let (predicting, picks) = {
                    let e = svc.engine.borrow();
                    (
                        e.predicting(),
                        crate::service::predicting_enter_picks(
                            e.predicting(),
                            e.manually_selected(),
                        ),
                    )
                };
                if picks {
                    // Manual pick via the element keeps today's
                    // uiless_commit() behavior (Commit session only).
                    // In integrated hosts a navigated Enter is claimed by
                    // the key sink (eat_key no longer yields it) and picks
                    // via the service path; the element-path manual pick
                    // gap is a pre-existing separate issue — do not reroute.
                    svc.uiless_commit();
                    true
                } else if predicting {
                    svc.dismiss_predictions();
                    false
                } else {
                    svc.uiless_commit();
                    true
                }
            }
            VK_ESCAPE => {
                crate::alog!("uiless: OnKeyDown VK_ESCAPE");
                // Avro: commit-and-stay.
                svc.uiless_commit();
                true
            }
            _ => false,
        };
        Ok(BOOL(eaten as i32))
    }

    fn ShowCandidateNumbers(&self) -> Result<BOOL> {
        Ok(BOOL(1)) // classic Avro number badges
    }

    fn FinalizeExactCompositionString(&self) -> Result<()> {
        crate::alog!("uiless: FinalizeExactCompositionString");
        // SAFETY: `svc` points at the TextService_Impl that created this child object; the child is kept alive by the service's IUnknown hold and TSF invokes it only on the service's apartment thread while that pointer is valid (see the constructor that received it).
        let svc = unsafe { &*self.svc };
        svc.uiless_commit();
        Ok(())
    }
}

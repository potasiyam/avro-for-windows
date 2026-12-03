//! UIA provider for the candidate window: screen readers discover the list
//! here (the `EVENT_OBJECT_IME_*` WinEvents only signal show/hide/change).
//! UIA calls providers on its OWN client threads, never the host UI thread:
//! providers read a `Mutex` snapshot + thread-safe user32 only, and
//! `Select` stores the index atomically for `process_key` to drain
//! (never edit sessions off-thread). Providers are stateless (hwnd + index).

use windows::core::{implement, ComObjectInner, Interface, Result, BOOL, BSTR, PCWSTR};
use windows::Win32::Foundation::{E_INVALIDARG, E_NOTIMPL, HWND, RECT};
use windows::Win32::System::Com::SAFEARRAY;
#[cfg(test)]
use windows::Win32::System::Ole::SafeArrayDestroy;
use windows::Win32::System::Ole::{
    SafeArrayAccessData, SafeArrayCreateVector, SafeArrayUnaccessData,
};
use windows::Win32::System::Variant::{VARIANT, VT_I4};
use windows::Win32::UI::Accessibility::{
    DockPosition, DockPosition_Bottom, DockPosition_Left, DockPosition_Right, DockPosition_Top,
    IDockProvider, IDockProvider_Impl, IRawElementProviderFragment,
    IRawElementProviderFragmentRoot, IRawElementProviderFragmentRoot_Impl,
    IRawElementProviderFragment_Impl, IRawElementProviderSimple, IRawElementProviderSimple_Impl,
    ISelectionItemProvider, ISelectionItemProvider_Impl, IValueProvider, IValueProvider_Impl,
    NavigateDirection, NavigateDirection_FirstChild, NavigateDirection_LastChild,
    NavigateDirection_NextSibling, NavigateDirection_Parent, NavigateDirection_PreviousSibling,
    ProviderOptions, ProviderOptions_ServerSideProvider, UIA_AutomationIdPropertyId,
    UIA_ButtonControlTypeId, UIA_ControlTypePropertyId, UIA_DockPatternId,
    UIA_HasKeyboardFocusPropertyId, UIA_IsEnabledPropertyId, UIA_IsKeyboardFocusablePropertyId,
    UIA_ListControlTypeId, UIA_ListItemControlTypeId, UIA_MenuClosedEventId, UIA_MenuOpenedEventId,
    UIA_NamePropertyId, UIA_SelectionItemPatternId, UIA_SelectionItem_ElementSelectedEventId,
    UIA_ValuePatternId, UiaAppendRuntimeId, UiaHostProviderFromHwnd, UiaRaiseAutomationEvent,
    UiaReturnRawElementProvider, UIA_EVENT_ID, UIA_E_ELEMENTNOTAVAILABLE,
};

/// Live list snapshot, refreshed by `update()` on the UI thread and read
/// (cloned under the mutex) from any UIA client thread.
#[derive(Clone, Default)]
pub(crate) struct UiaSnapshot {
    pub items: Vec<String>,
    pub selected: usize,
    pub row_h: i32,
    pub caption_h: i32,
    pub width: i32,
    /// The list holds next-word predictions (LM successors), not the
    /// conversions of the word being typed. Decides the AutomationId.
    pub predicting: bool,
}

/// Pure row hit-test (unit-tested): which row contains screen y, if any.
pub(crate) fn row_at_point(
    y: f64,
    top: f64,
    caption_h: f64,
    row_h: f64,
    n: usize,
) -> Option<usize> {
    if row_h <= 0.0 || n == 0 {
        return None;
    }
    let rel = y - top - caption_h;
    if rel < 0.0 {
        return None;
    }
    let i = (rel / row_h) as usize;
    if i < n {
        Some(i)
    } else {
        None
    }
}

/// UIA has no element here: the documented answer is
/// UIA_E_ELEMENTNOTAVAILABLE (zeroing a NonNull-wrapping interface is UB).
fn no_element() -> windows::core::Error {
    windows::core::Error::from_hresult(windows::core::HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32))
}

/// Live snapshot for a provider's HWND. Under `cfg(test)` a mocked snapshot
/// may be injected so a stateless provider can be exercised without a real
/// candidate window; production always reads the window's live mutex snapshot.
fn snapshot_for(hwnd: HWND) -> Option<UiaSnapshot> {
    #[cfg(test)]
    if let Some(snap) = tests::mock_snapshot() {
        return Some(snap);
    }
    crate::candidate_window::uia_snapshot(hwnd)
}

fn runtime_id(hwnd: HWND, index: i32) -> *mut SAFEARRAY {
    // SAFETY: local SAFEARRAY with fixed element count; access/unaccess/destroy paired on the same handle.
    unsafe {
        let sa = SafeArrayCreateVector(VT_I4, 0, 3);
        if sa.is_null() {
            return sa;
        }
        let mut data: *mut i32 = std::ptr::null_mut();
        let ppv = &mut data as *mut *mut i32 as *mut *mut core::ffi::c_void;
        if SafeArrayAccessData(sa, ppv).is_ok() {
            *data.add(0) = UiaAppendRuntimeId as i32;
            *data.add(1) = hwnd.0 as isize as i32;
            *data.add(2) = index;
            let _ = SafeArrayUnaccessData(sa);
        }
        sa
    }
}

#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    IRawElementProviderFragmentRoot
)]
pub(crate) struct CandidateProvider {
    hwnd: HWND,
}

#[implement(IRawElementProviderSimple, IRawElementProviderFragment)]
pub(crate) struct CandidateRowProvider {
    hwnd: HWND,
    index: usize,
}

#[implement(ISelectionItemProvider)]
pub(crate) struct CandidateRowSelector {
    hwnd: HWND,
    index: usize,
}

/// Read-only Value pattern for a candidate row: screen readers announce the
/// row's text through `IValueProvider::Value` (SelectionItem alone only
/// reports selected state). Stateless (hwnd + index) — safe on UIA threads.
#[implement(IValueProvider)]
pub(crate) struct CandidateRowValue {
    hwnd: HWND,
    index: usize,
}

/// Best-effort Dock pattern for the candidate window: a topmost popup that
/// normally hangs just below the caret (flipping above near the screen
/// bottom). With no caret in the provider we report the screen edge the window
/// sits nearest, defaulting to Bottom when geometry is unavailable.
/// Stateless (hwnd) — safe on UIA client threads.
#[implement(IDockProvider)]
pub(crate) struct CandidateWindowDock {
    hwnd: HWND,
}

fn root_iface(hwnd: HWND) -> IRawElementProviderSimple {
    CandidateProvider { hwnd }.into_object().to_interface()
}

fn row_iface(hwnd: HWND, index: usize) -> IRawElementProviderFragment {
    CandidateRowProvider { hwnd, index }
        .into_object()
        .to_interface()
}

fn row_simple(hwnd: HWND, index: usize) -> IRawElementProviderSimple {
    CandidateRowProvider { hwnd, index }
        .into_object()
        .to_interface()
}

/// Entry for WM_GETOBJECT (candidate_window.rs): a fresh root provider.
/// Stateless - safe to create on any thread.
pub(crate) fn root_for_window(hwnd: HWND) -> Option<IRawElementProviderSimple> {
    if hwnd.is_invalid() {
        return None;
    }
    Some(root_iface(hwnd))
}

// SAFETY: UiaRaiseAutomationEvent on our own provider interface; the borrowed ref is converted by the binding and valid for the call.
fn raise(simple: &IRawElementProviderSimple, id: UIA_EVENT_ID) {
    unsafe {
        let _ = UiaRaiseAutomationEvent(simple, id);
    }
}

/// MenuOpened/MenuClosed around show/hide (candidate_window.rs).
pub(crate) fn raise_menu(hwnd: HWND, opened: bool) {
    let id = if opened {
        UIA_MenuOpenedEventId
    } else {
        UIA_MenuClosedEventId
    };
    raise(&root_iface(hwnd), id);
    crate::alog!("a11y: UIA Menu{}", if opened { "Opened" } else { "Closed" });
}

/// ElementSelected for the newly selected row (called from update()).
pub(crate) fn raise_selected(hwnd: HWND, index: usize) {
    raise(
        &row_simple(hwnd, index),
        UIA_SelectionItem_ElementSelectedEventId,
    );
    crate::alog!("a11y: UIA ElementSelected({index})");
}

impl IRawElementProviderSimple_Impl for CandidateProvider_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider)
    }

    fn GetPatternProvider(
        &self,
        patternid: windows::Win32::UI::Accessibility::UIA_PATTERN_ID,
    ) -> Result<windows::core::IUnknown> {
        if patternid == UIA_DockPatternId {
            let dock: IDockProvider = CandidateWindowDock { hwnd: self.hwnd }
                .into_object()
                .to_interface();
            Ok(dock.cast::<windows::core::IUnknown>()?)
        } else {
            Err(no_element()) // root exposes no other patterns
        }
    }

    fn GetPropertyValue(
        &self,
        propertyid: windows::Win32::UI::Accessibility::UIA_PROPERTY_ID,
    ) -> Result<VARIANT> {
        if propertyid == UIA_NamePropertyId {
            Ok(VARIANT::from(BSTR::from("Avro Keyboard candidates")))
        } else if propertyid == UIA_ControlTypePropertyId {
            Ok(VARIANT::from(UIA_ListControlTypeId.0))
        } else if propertyid == UIA_IsKeyboardFocusablePropertyId
            || propertyid == UIA_HasKeyboardFocusPropertyId
        {
            Ok(VARIANT::from(false))
        } else if propertyid == UIA_IsEnabledPropertyId {
            Ok(VARIANT::from(true))
        } else if propertyid == UIA_AutomationIdPropertyId {
            // MS IME requirements, section "IME accessibility": candidate
            // lists expose AutomationId "IME_Candidate_Window"
            // (conversion) / "IME_Prediction_Window" (prediction).
            let id = match snapshot_for(self.hwnd) {
                Some(snap) if snap.predicting => "IME_Prediction_Window",
                _ => "IME_Candidate_Window",
            };
            Ok(VARIANT::from(BSTR::from(id)))
        } else {
            Ok(VARIANT::default()) // VT_EMPTY = not supported (UIA-correct)
        }
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        // SAFETY: hosts our provider behind the OS host provider for our own hwnd; failure mapped to None.
        unsafe { UiaHostProviderFromHwnd(self.hwnd) }
    }
}

impl IRawElementProviderFragment_Impl for CandidateProvider_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
        let snap = crate::candidate_window::uia_snapshot(self.hwnd).unwrap_or_default();
        let n = snap.items.len();
        match direction {
            d if d == NavigateDirection_FirstChild => {
                if n > 0 {
                    Ok(row_iface(self.hwnd, 0))
                } else {
                    Err(no_element())
                }
            }
            d if d == NavigateDirection_LastChild => {
                if n > 0 {
                    Ok(row_iface(self.hwnd, n - 1))
                } else {
                    Err(no_element())
                }
            }
            _ => Err(no_element()), // Parent/NextSibling/PreviousSibling: none
        }
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        Ok(runtime_id(self.hwnd, -1))
    }

    fn BoundingRectangle(&self) -> Result<windows::Win32::UI::Accessibility::UiaRect> {
        let mut rc = RECT::default();
        // SAFETY: Win32 call with local in/out buffers and handles owned by this window/object; failures checked or explicitly ignored by design.
        unsafe {
            use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
            if GetWindowRect(self.hwnd, &mut rc).is_err() {
                return Err(E_INVALIDARG.into());
            }
        }
        Ok(windows::Win32::UI::Accessibility::UiaRect {
            left: rc.left as f64,
            top: rc.top as f64,
            width: (rc.right - rc.left) as f64,
            height: (rc.bottom - rc.top) as f64,
        })
    }

    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn SetFocus(&self) -> Result<()> {
        Err(E_NOTIMPL.into()) // NOACTIVATE window: not focusable by design
    }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(CandidateProvider { hwnd: self.hwnd }
            .into_object()
            .to_interface())
    }
}

impl IRawElementProviderFragmentRoot_Impl for CandidateProvider_Impl {
    fn ElementProviderFromPoint(&self, x: f64, y: f64) -> Result<IRawElementProviderFragment> {
        let _ = x;
        let snap = crate::candidate_window::uia_snapshot(self.hwnd).unwrap_or_default();
        let mut rc = RECT::default();
        // SAFETY: Win32 call with local in/out buffers and handles owned by this window/object; failures checked or explicitly ignored by design.
        unsafe {
            use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
            if GetWindowRect(self.hwnd, &mut rc).is_err() {
                return Err(no_element());
            }
        }
        match row_at_point(
            y,
            rc.top as f64,
            snap.caption_h as f64,
            snap.row_h as f64,
            snap.items.len(),
        ) {
            Some(i) => Ok(row_iface(self.hwnd, i)),
            None => Err(no_element()),
        }
    }

    fn GetFocus(&self) -> Result<IRawElementProviderFragment> {
        // The window never takes focus; report the selected row so tools
        // land somewhere meaningful.
        let snap = crate::candidate_window::uia_snapshot(self.hwnd).unwrap_or_default();
        if snap.items.is_empty() {
            return Err(no_element());
        }
        let sel = snap.selected.min(snap.items.len() - 1);
        Ok(row_iface(self.hwnd, sel))
    }
}

impl IRawElementProviderSimple_Impl for CandidateRowProvider_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider)
    }

    fn GetPatternProvider(
        &self,
        patternid: windows::Win32::UI::Accessibility::UIA_PATTERN_ID,
    ) -> Result<windows::core::IUnknown> {
        if patternid == UIA_SelectionItemPatternId {
            let sel: ISelectionItemProvider = CandidateRowSelector {
                hwnd: self.hwnd,
                index: self.index,
            }
            .into_object()
            .to_interface();
            Ok(sel.cast::<windows::core::IUnknown>()?)
        } else if patternid == UIA_ValuePatternId {
            let val: IValueProvider = CandidateRowValue {
                hwnd: self.hwnd,
                index: self.index,
            }
            .into_object()
            .to_interface();
            Ok(val.cast::<windows::core::IUnknown>()?)
        } else {
            Err(no_element())
        }
    }

    fn GetPropertyValue(
        &self,
        propertyid: windows::Win32::UI::Accessibility::UIA_PROPERTY_ID,
    ) -> Result<VARIANT> {
        let snap = crate::candidate_window::uia_snapshot(self.hwnd).unwrap_or_default();
        if propertyid == UIA_NamePropertyId {
            let name = snap.items.get(self.index).cloned().unwrap_or_default();
            Ok(VARIANT::from(BSTR::from(name.as_str())))
        } else if propertyid == UIA_ControlTypePropertyId {
            Ok(VARIANT::from(UIA_ListItemControlTypeId.0))
        } else if propertyid == UIA_IsKeyboardFocusablePropertyId
            || propertyid == UIA_HasKeyboardFocusPropertyId
        {
            Ok(VARIANT::from(false))
        } else if propertyid == UIA_IsEnabledPropertyId {
            Ok(VARIANT::from(true))
        } else {
            Ok(VARIANT::default())
        }
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        // SAFETY: hosts our provider behind the OS host provider for our own hwnd; failure mapped to None.
        unsafe { UiaHostProviderFromHwnd(self.hwnd) }
    }
}

impl IRawElementProviderFragment_Impl for CandidateRowProvider_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
        let snap = crate::candidate_window::uia_snapshot(self.hwnd).unwrap_or_default();
        let n = snap.items.len();
        match direction {
            d if d == NavigateDirection_Parent => Ok(CandidateProvider { hwnd: self.hwnd }
                .into_object()
                .to_interface()),
            d if d == NavigateDirection_NextSibling => {
                if self.index + 1 < n {
                    Ok(row_iface(self.hwnd, self.index + 1))
                } else {
                    Err(no_element())
                }
            }
            d if d == NavigateDirection_PreviousSibling => {
                if self.index > 0 && self.index < n {
                    Ok(row_iface(self.hwnd, self.index - 1))
                } else {
                    Err(no_element())
                }
            }
            _ => Err(no_element()),
        }
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        Ok(runtime_id(self.hwnd, self.index as i32))
    }

    fn BoundingRectangle(&self) -> Result<windows::Win32::UI::Accessibility::UiaRect> {
        let snap = crate::candidate_window::uia_snapshot(self.hwnd).unwrap_or_default();
        let mut rc = RECT::default();
        // SAFETY: Win32 call with local in/out buffers and handles owned by this window/object; failures checked or explicitly ignored by design.
        unsafe {
            use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
            if GetWindowRect(self.hwnd, &mut rc).is_err() {
                return Err(E_INVALIDARG.into());
            }
        }
        let top = rc.top as f64 + snap.caption_h as f64 + self.index as f64 * snap.row_h as f64;
        Ok(windows::Win32::UI::Accessibility::UiaRect {
            left: rc.left as f64,
            top,
            width: snap.width as f64,
            height: snap.row_h as f64,
        })
    }

    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn SetFocus(&self) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(CandidateProvider { hwnd: self.hwnd }
            .into_object()
            .to_interface())
    }
}

impl ISelectionItemProvider_Impl for CandidateRowSelector_Impl {
    fn Select(&self) -> Result<()> {
        // Never run edit sessions here: UIA calls arrive on client threads
        // with no TSF context. process_key drains the pending index.
        if let Some(svc) = crate::candidate_window::uia_service(self.hwnd) {
            // SAFETY: svc comes from uia_service(hwnd), which null-checks GWLP_USERDATA within the window's lifetime; request_uia_select only writes an atomic Cell (never runs edit sessions on UIA client threads).
            unsafe {
                (*svc).request_uia_select(self.index);
            }
            crate::alog!("a11y: UIA Select({})", self.index);
        }
        Ok(())
    }

    fn AddToSelection(&self) -> Result<()> {
        self.Select() // single-select list: same as Select
    }

    fn RemoveFromSelection(&self) -> Result<()> {
        Err(E_NOTIMPL.into()) // single-select: IME lists don't deselect
    }

    fn IsSelected(&self) -> Result<BOOL> {
        let snap = crate::candidate_window::uia_snapshot(self.hwnd).unwrap_or_default();
        Ok(BOOL(
            (snap.selected == self.index && !snap.items.is_empty()) as i32,
        ))
    }

    fn SelectionContainer(&self) -> Result<IRawElementProviderSimple> {
        Ok(root_iface(self.hwnd))
    }
}

impl IValueProvider_Impl for CandidateRowValue_Impl {
    fn SetValue(&self, _val: &PCWSTR) -> Result<()> {
        Err(E_NOTIMPL.into()) // read-only: candidates come from the engine
    }

    fn Value(&self) -> Result<BSTR> {
        let snap = snapshot_for(self.hwnd).unwrap_or_default();
        let text = snap.items.get(self.index).cloned().unwrap_or_default();
        Ok(BSTR::from(text.as_str()))
    }

    fn IsReadOnly(&self) -> Result<BOOL> {
        Ok(BOOL(1))
    }
}

impl IDockProvider_Impl for CandidateWindowDock_Impl {
    fn SetDockPosition(&self, _dockposition: DockPosition) -> Result<()> {
        Err(E_NOTIMPL.into()) // placement is owned by candidate_window::show_at
    }

    fn DockPosition(&self) -> Result<DockPosition> {
        use windows::Win32::UI::WindowsAndMessaging::{
            GetSystemMetrics, GetWindowRect, SM_CXSCREEN, SM_CYSCREEN,
        };

        let mut rc = RECT::default();
        // SAFETY: local RECT out-buffer and our own hwnd; GetWindowRect failure is handled below.
        if unsafe { GetWindowRect(self.hwnd, &mut rc) }.is_err() {
            return Ok(DockPosition_Bottom);
        }
        let sw = unsafe { GetSystemMetrics(SM_CXSCREEN) } as f64;
        let sh = unsafe { GetSystemMetrics(SM_CYSCREEN) } as f64;
        if sw <= 0.0 || sh <= 0.0 {
            return Ok(DockPosition_Bottom);
        }
        let cx = (rc.left as f64 + rc.right as f64) / 2.0;
        let cy = (rc.top as f64 + rc.bottom as f64) / 2.0;
        // Nearest screen edge wins; Bottom is the default (list below caret).
        let mut best = DockPosition_Bottom;
        let mut best_d = sh - cy;
        let top_d = cy;
        if top_d < best_d {
            best = DockPosition_Top;
            best_d = top_d;
        }
        let right_d = sw - cx;
        if right_d < best_d {
            best = DockPosition_Right;
            best_d = right_d;
        }
        if cx < best_d {
            best = DockPosition_Left;
        }
        Ok(best)
    }
}

pub(crate) fn return_provider(
    hwnd: HWND,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::UI::WindowsAndMessaging::OBJID_CLIENT;
    if (lparam.0 as i32) != OBJID_CLIENT.0 {
        return windows::Win32::Foundation::LRESULT(0);
    }
    match root_for_window(hwnd) {
        // SAFETY: UIA client-entry call with our own provider interface; wparam/lparam are the WM_GETOBJECT parameters forwarded verbatim.
        Some(root) => unsafe { UiaReturnRawElementProvider(hwnd, wparam, lparam, &root) },
        None => windows::Win32::Foundation::LRESULT(0),
    }
}

/// Minimal root provider for the floating mode pill (#133 L4): Name +
/// AutomationId per the #165 scheme — the MS IME accessibility family the
/// candidate list answers with "IME_Candidate_Window"; the pill answers
/// "IME_Mode_Pill". Leaf element: no fragments, no patterns (click-only;
/// screen readers announce it through Name/ControlType and fall through to
/// the host HWND provider for geometry/navigation). Stateless (hwnd) —
/// safe on UIA client threads, like the candidate provider.
#[implement(IRawElementProviderSimple)]
pub(crate) struct PillProvider {
    hwnd: HWND,
}

impl IRawElementProviderSimple_Impl for PillProvider_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider)
    }

    fn GetPatternProvider(
        &self,
        _patternid: windows::Win32::UI::Accessibility::UIA_PATTERN_ID,
    ) -> Result<windows::core::IUnknown> {
        Err(no_element()) // leaf: no patterns (see struct comment)
    }

    fn GetPropertyValue(
        &self,
        propertyid: windows::Win32::UI::Accessibility::UIA_PROPERTY_ID,
    ) -> Result<VARIANT> {
        if propertyid == UIA_NamePropertyId {
            Ok(VARIANT::from(BSTR::from("Avro Keyboard mode")))
        } else if propertyid == UIA_ControlTypePropertyId {
            Ok(VARIANT::from(UIA_ButtonControlTypeId.0))
        } else if propertyid == UIA_AutomationIdPropertyId {
            Ok(VARIANT::from(BSTR::from("IME_Mode_Pill")))
        } else if propertyid == UIA_IsEnabledPropertyId {
            Ok(VARIANT::from(true))
        } else if propertyid == UIA_HasKeyboardFocusPropertyId
            || propertyid == UIA_IsKeyboardFocusablePropertyId
        {
            Ok(VARIANT::from(false))
        } else {
            Ok(VARIANT::default()) // VT_EMPTY = not supported (UIA-correct)
        }
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        // SAFETY: hosts our provider behind the OS host provider for our own hwnd; failure mapped to caller-visible error like the candidate root.
        unsafe { UiaHostProviderFromHwnd(self.hwnd) }
    }
}

/// Entry for WM_GETOBJECT from the PILL wndproc (candidate_window.rs) —
/// same contract as `return_provider`.
pub(crate) fn return_pill_provider(
    hwnd: HWND,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::UI::WindowsAndMessaging::OBJID_CLIENT;
    if (lparam.0 as i32) != OBJID_CLIENT.0 || hwnd.is_invalid() {
        return windows::Win32::Foundation::LRESULT(0);
    }
    let provider: IRawElementProviderSimple = PillProvider { hwnd }.into_object().to_interface();
    // SAFETY: UIA client-entry call with our own provider interface; wparam/lparam are the WM_GETOBJECT parameters forwarded verbatim.
    unsafe { UiaReturnRawElementProvider(hwnd, wparam, lparam, &provider) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hit_test_rows() {
        // top=100, caption=16, row_h=22, 3 rows: [116..138), [138..160), [160..182)
        assert_eq!(row_at_point(100.0, 100.0, 16.0, 22.0, 3), None); // caption
        assert_eq!(row_at_point(116.0, 100.0, 16.0, 22.0, 3), Some(0));
        assert_eq!(row_at_point(137.9, 100.0, 16.0, 22.0, 3), Some(0));
        assert_eq!(row_at_point(138.0, 100.0, 16.0, 22.0, 3), Some(1));
        assert_eq!(row_at_point(181.9, 100.0, 16.0, 22.0, 3), Some(2));
        assert_eq!(row_at_point(182.0, 100.0, 16.0, 22.0, 3), None); // past end
        assert_eq!(row_at_point(50.0, 100.0, 16.0, 22.0, 3), None); // above
        assert_eq!(row_at_point(150.0, 100.0, 16.0, 0.0, 3), None); // degenerate
        assert_eq!(row_at_point(150.0, 100.0, 16.0, 22.0, 0), None); // empty
    }

    #[test]
    fn runtime_id_shape() {
        let hwnd = HWND(0x1234 as *mut core::ffi::c_void);
        let sa = runtime_id(hwnd, 2);
        assert!(!sa.is_null());
        unsafe {
            let mut data: *mut i32 = std::ptr::null_mut();
            let ppv = &mut data as *mut *mut i32 as *mut *mut core::ffi::c_void;
            SafeArrayAccessData(sa, ppv).unwrap();
            assert_eq!(*data.add(0), UiaAppendRuntimeId as i32);
            assert_eq!(*data.add(1), 0x1234);
            assert_eq!(*data.add(2), 2);
            let _ = SafeArrayUnaccessData(sa);
            let _ = SafeArrayDestroy(sa);
        }
    }

    #[test]
    fn root_provider_automation_id_is_ime_candidate_window() {
        use windows::Win32::System::Variant::VT_BSTR;

        let obj = CandidateProvider {
            hwnd: HWND(std::ptr::null_mut()),
        }
        .into_object();
        let v = obj
            .GetPropertyValue(UIA_AutomationIdPropertyId)
            .expect("GetPropertyValue failed");
        // SAFETY: reading the union of a VARIANT our own provider just built
        // via VARIANT::from(BSTR) (vt == VT_BSTR, payload in bstrVal); the
        // BSTR is only read - VARIANT's own Drop still runs.
        unsafe {
            assert_eq!(v.Anonymous.Anonymous.vt, VT_BSTR);
            assert_eq!(
                v.Anonymous.Anonymous.Anonymous.bstrVal.to_string(),
                "IME_Candidate_Window"
            );
        }
    }

    fn automation_id(hwnd_isize: isize) -> String {
        use windows::Win32::System::Variant::VT_BSTR;

        let obj = CandidateProvider {
            hwnd: HWND(hwnd_isize as *mut core::ffi::c_void),
        }
        .into_object();
        let v = obj
            .GetPropertyValue(UIA_AutomationIdPropertyId)
            .expect("GetPropertyValue failed");
        // SAFETY: reading the union of a VARIANT our own provider just built
        // via VARIANT::from(BSTR) (vt == VT_BSTR, payload in bstrVal); the
        // BSTR is only read - VARIANT's own Drop still runs.
        unsafe {
            assert_eq!(v.Anonymous.Anonymous.vt, VT_BSTR);
            v.Anonymous.Anonymous.Anonymous.bstrVal.to_string()
        }
    }

    // A null HWND is no real window: `snapshot_for` falls through to the
    // mock, which is unset here, so this is the "no snapshot" answer.
    #[test]
    fn root_provider_automation_id_without_snapshot_is_ime_candidate_window() {
        clear_mock_snapshot();
        assert_eq!(automation_id(0), "IME_Candidate_Window");
    }

    #[test]
    fn root_provider_automation_id_follows_the_snapshot_mode() {
        set_mock_snapshot(UiaSnapshot {
            items: vec!["আমি".to_string()],
            selected: 0,
            ..Default::default()
        });
        assert_eq!(automation_id(0), "IME_Candidate_Window");
        clear_mock_snapshot();

        set_mock_snapshot(UiaSnapshot {
            items: vec!["আমি".to_string()],
            predicting: true,
            ..Default::default()
        });
        assert_eq!(automation_id(0), "IME_Prediction_Window");
        clear_mock_snapshot();
    }

    #[test]
    fn pill_provider_name_and_automation_id_follow_the_165_scheme() {
        use windows::Win32::System::Variant::VT_BSTR;

        let obj = PillProvider {
            hwnd: HWND(std::ptr::null_mut()),
        }
        .into_object();
        let id = obj
            .GetPropertyValue(UIA_AutomationIdPropertyId)
            .expect("GetPropertyValue failed");
        // SAFETY: reading the union of a VARIANT our own provider just built via VARIANT::from(BSTR) (vt == VT_BSTR, payload in bstrVal); the BSTR is only read - VARIANT's own Drop still runs.
        unsafe {
            assert_eq!(id.Anonymous.Anonymous.vt, VT_BSTR);
            assert_eq!(
                id.Anonymous.Anonymous.Anonymous.bstrVal.to_string(),
                "IME_Mode_Pill"
            );
        }
        let name = obj
            .GetPropertyValue(UIA_NamePropertyId)
            .expect("GetPropertyValue failed");
        // SAFETY: same VARIANT shape as the AutomationId read above (our own provider's VARIANT::from(BSTR) result).
        unsafe {
            assert_eq!(name.Anonymous.Anonymous.vt, VT_BSTR);
            assert_eq!(
                name.Anonymous.Anonymous.Anonymous.bstrVal.to_string(),
                "Avro Keyboard mode"
            );
        }
    }

    #[test]
    fn root_provider_unknown_property_stays_vt_empty() {
        use windows::Win32::System::Variant::VT_EMPTY;
        use windows::Win32::UI::Accessibility::UIA_HelpTextPropertyId;

        let obj = CandidateProvider {
            hwnd: HWND(std::ptr::null_mut()),
        }
        .into_object();
        let v = obj
            .GetPropertyValue(UIA_HelpTextPropertyId)
            .expect("GetPropertyValue failed");
        // SAFETY: reading the vt discriminant of a VARIANT returned by our own provider.
        unsafe {
            assert_eq!(v.Anonymous.Anonymous.vt, VT_EMPTY);
        }
    }

    // Test-only snapshot injection: lets a mocked candidate row carry a known
    // string without a real HWND/WindowState (providers are stateless on UIA
    // client threads). The borrow ends before any COM call (panic-safety rule).
    thread_local! {
        static MOCK_SNAPSHOT: std::cell::RefCell<Option<UiaSnapshot>> =
            const { std::cell::RefCell::new(None) };
    }

    pub(super) fn mock_snapshot() -> Option<UiaSnapshot> {
        MOCK_SNAPSHOT.with(|c| c.borrow().clone())
    }

    fn set_mock_snapshot(snap: UiaSnapshot) {
        MOCK_SNAPSHOT.with(|c| *c.borrow_mut() = Some(snap));
    }

    fn clear_mock_snapshot() {
        MOCK_SNAPSHOT.with(|c| *c.borrow_mut() = None);
    }

    #[test]
    fn candidate_row_exposes_readonly_value_pattern() {
        use windows::Win32::UI::Accessibility::{IValueProvider, UIA_ValuePatternId};

        set_mock_snapshot(UiaSnapshot {
            items: vec!["আমার কণ্ডিদেট".to_string(), "দ্বিতীয়".to_string()],
            selected: 0,
            ..Default::default()
        });

        let row = CandidateRowProvider {
            hwnd: HWND(0x1234 as *mut core::ffi::c_void),
            index: 0,
        }
        .into_object();
        let pat = row
            .GetPatternProvider(UIA_ValuePatternId)
            .expect("Value pattern provider missing");
        assert!(
            !Interface::as_raw(&pat).is_null(),
            "Value pattern provider null"
        );
        let val: IValueProvider = pat.cast().expect("cast to IValueProvider failed");
        // SAFETY: valid interface obtained from our own provider's GetPatternProvider; calls on it are well-formed UIA pattern calls.
        unsafe {
            assert_eq!(
                val.Value().expect("Value() failed").to_string(),
                "আমার কণ্ডিদেট"
            );
            assert_ne!(val.IsReadOnly().expect("IsReadOnly() failed").0, 0);
        }
        clear_mock_snapshot();
    }

    #[test]
    fn candidate_window_exposes_dock_pattern() {
        use windows::Win32::UI::Accessibility::{
            DockPosition_Bottom, IDockProvider, UIA_DockPatternId,
        };

        let root = CandidateProvider {
            hwnd: HWND(std::ptr::null_mut()),
        }
        .into_object();
        let pat = root
            .GetPatternProvider(UIA_DockPatternId)
            .expect("Dock pattern provider missing");
        assert!(
            !Interface::as_raw(&pat).is_null(),
            "Dock pattern provider null"
        );
        let dock: IDockProvider = pat.cast().expect("cast to IDockProvider failed");
        // No live HWND in the test -> best-effort default (below the caret line).
        // SAFETY: valid interface obtained from our own provider's GetPatternProvider; call on it is a well-formed UIA pattern call.
        unsafe {
            assert_eq!(
                dock.DockPosition().expect("DockPosition() failed"),
                DockPosition_Bottom
            );
        }
    }
}

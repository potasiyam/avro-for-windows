//! Language-bar mode button (`GUID_LBI_INPUTMODE`): reflects the OPENCLOSE
//! compartment (open = Bangla, closed = Latin); click toggles it. Weasel
//! `LanguageBar.cpp` contract: AddItem at Activate, RemoveItem at Deactivate, `OnUpdate` on state change.
//! Win11's Input Indicator badge ignores TIP items — legacy language bar only.

use windows::core::{implement, ComObjectInner, Interface, Result, BOOL, BSTR, GUID};
use windows::Win32::Foundation::{E_INVALIDARG, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateCompatibleDC, CreateFontW, DeleteDC, DeleteObject, DrawTextW, FillRect,
    GetStockObject, SelectObject, SetBkMode, SetTextColor, BLACK_BRUSH, CLEARTYPE_QUALITY,
    CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DT_CENTER, DT_SINGLELINE, DT_VCENTER, HBRUSH,
    OUT_DEFAULT_PRECIS, TRANSPARENT,
};
use windows::Win32::UI::TextServices::{
    ITfLangBarItem, ITfLangBarItemButton, ITfLangBarItemButton_Impl, ITfLangBarItemSink,
    ITfLangBarItem_Impl, ITfMenu, ITfSource, ITfSource_Impl, TfLBIClick, GUID_LBI_INPUTMODE,
    TF_LANGBARITEMINFO, TF_LBI_CLK_LEFT, TF_LBI_ICON, TF_LBI_STATUS, TF_LBI_STATUS_HIDDEN,
    TF_LBI_STYLE_BTN_BUTTON, TF_LBI_STYLE_SHOWNINTRAY,
};
use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, DestroyIcon, HICON, ICONINFO};

use crate::service::TextService_Impl;

/// Fixed sort order (weasel uses 1).
const SORT_ORDER: u32 = 1;
/// Advise cookie (weasel uses a fixed cookie; single sink).
const SINK_COOKIE: u32 = 0x4156524F; // "AVRO"

fn wide_desc() -> [u16; 32] {
    let mut buf = [0u16; 32];
    for (i, c) in "Avro Keyboard".encode_utf16().enumerate() {
        if i + 1 < buf.len() {
            buf[i] = c;
        }
    }
    buf
}

/// Runtime-generated 16x16 state icon: white glyph on a solid rounded dot
/// ("অ" on Avro red open, "A" on slate closed). Self-contained (no .ico
/// resource in the DLL); cached per button.
fn make_icon(open: bool) -> HICON {
    // SAFETY: Win32 call with local in/out buffers and handles owned by this window/object; failures checked or explicitly ignored by design.
    unsafe {
        let size = 16i32;
        let hdc = CreateCompatibleDC(None);
        if hdc.is_invalid() {
            return HICON::default();
        }
        let bmp = CreateBitmap(size, size, 1, 32, None);
        if bmp.is_invalid() {
            let _ = DeleteDC(hdc);
            return HICON::default();
        }
        let old_bmp = SelectObject(hdc, bmp.into());
        // Transparent base (alpha 0 everywhere first).
        let black = GetStockObject(BLACK_BRUSH);
        let mut rc = RECT {
            left: 0,
            top: 0,
            right: size,
            bottom: size,
        };
        FillRect(hdc, &rc, HBRUSH(black.0));
        // The brush MUST be selected: RoundRect fills with the DC's current
        // brush (unselected, the icon rendered white-on-white).
        let bg: u32 = if open { 0x00282CD0 } else { 0x00606060 }; // Avro red / slate
        let brush = windows::Win32::Graphics::Gdi::CreateSolidBrush(
            windows::Win32::Foundation::COLORREF(bg),
        );
        let old_brush = SelectObject(hdc, brush.into());
        let _ = windows::Win32::Graphics::Gdi::RoundRect(hdc, 0, 0, size + 1, size + 1, 6, 6);
        let _ = SelectObject(hdc, old_brush);
        let _ = DeleteObject(brush.into());
        // White glyph on top.
        let face: Vec<u16> = "Nirmala UI\0".encode_utf16().collect();
        let font = CreateFontW(
            -12,
            0,
            0,
            0,
            700,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            0,
            windows::core::PCWSTR(face.as_ptr()),
        );
        let old_font = SelectObject(hdc, font.into());
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, windows::Win32::Foundation::COLORREF(0x00FFFFFF));
        let glyph: Vec<u16> = if open {
            // B_A, not a typed literal — the "never introduce a char literal
            // when a constant exists" rule (audit #118, F-10).
            format!("{}\0", avro_keyboard_parser::bangla::B_A)
                .encode_utf16()
                .collect()
        } else {
            "A\0".encode_utf16().collect()
        };
        let mut glyph = glyph;
        DrawTextW(
            hdc,
            &mut glyph,
            &mut rc,
            DT_CENTER | DT_SINGLELINE | DT_VCENTER,
        );
        let _ = SelectObject(hdc, old_font);
        let _ = DeleteObject(font.into());
        let _ = SelectObject(hdc, old_bmp);
        let _ = DeleteDC(hdc);
        // Fix the alpha channel (GDI text leaves it 0): any non-black
        // pixel becomes opaque.
        let mut bits = [0u32; 256];
        let got = windows::Win32::Graphics::Gdi::GetBitmapBits(
            bmp,
            (bits.len() * 4) as i32,
            bits.as_mut_ptr() as *mut core::ffi::c_void,
        );
        let mut icon = HICON::default();
        if got == (bits.len() * 4) as i32 {
            for px in bits.iter_mut() {
                if *px & 0x00FF_FFFF != 0 {
                    *px |= 0xFF00_0000;
                }
            }
            let _ = windows::Win32::Graphics::Gdi::SetBitmapBits(
                bmp,
                (bits.len() * 4) as u32,
                bits.as_ptr() as *const core::ffi::c_void,
            );
            // Explicit zeroed 1bpp mask (fully opaque): a NULL mask + zero
            // alpha is rejected by CreateIconIndirect; uninitialized is
            // random transparency.
            let zero = [0u8; 64]; // 16x16 1bpp, 4-byte stride
            let mask = CreateBitmap(
                size,
                size,
                1,
                1,
                Some(zero.as_ptr() as *const core::ffi::c_void),
            );
            let info = ICONINFO {
                fIcon: BOOL(1),
                xHotspot: 0,
                yHotspot: 0,
                hbmMask: mask,
                hbmColor: bmp,
            };
            if let Ok(h) = CreateIconIndirect(&info) {
                icon = h;
            }
            // CreateIconIndirect copies the bitmaps; the mask is ours to
            // free on either path.
            let _ = DeleteObject(mask.into());
        }
        let _ = DeleteObject(bmp.into());
        icon
    }
}

#[implement(ITfLangBarItem, ITfLangBarItemButton, ITfSource)]
pub(crate) struct LangBarButton {
    svc: *const TextService_Impl,
    #[allow(dead_code)]
    keep_alive: windows::core::IUnknown,
    status: std::cell::Cell<u32>,
    sink: std::cell::RefCell<Option<ITfLangBarItemSink>>,
    /// Cached [open, closed] icons (built lazily; destroyed on Drop).
    icons: std::cell::RefCell<[HICON; 2]>,
}

impl Drop for LangBarButton {
    fn drop(&mut self) {
        for h in self.icons.borrow().iter() {
            if !h.is_invalid() {
                // SAFETY: Win32 call with local in/out buffers and handles owned by this window/object; failures checked or explicitly ignored by design.
                unsafe {
                    let _ = DestroyIcon(*h);
                }
            }
        }
    }
}

impl LangBarButton {
    pub(crate) fn new(svc: *const TextService_Impl, keep_alive: windows::core::IUnknown) -> Self {
        Self {
            svc,
            keep_alive,
            status: std::cell::Cell::new(0),
            sink: std::cell::RefCell::new(None),
            icons: std::cell::RefCell::new([HICON::default(), HICON::default()]),
        }
    }

    fn notify(&self, flags: u32) {
        let sink = self.sink.borrow().clone(); // bind first (hygiene)
        if let Some(sink) = sink {
            // SAFETY: COM call on an interface obtained/validated above in the same function; out-params are locals; failures are handled, never unwrapped.
            unsafe {
                let _ = sink.OnUpdate(flags);
            }
        }
    }

    /// Re-query icon/tooltip/status (called after compartment changes).
    pub(crate) fn refresh(&self) {
        self.notify(TF_LBI_ICON | TF_LBI_STATUS);
    }

    fn icon_for(&self, open: bool) -> HICON {
        let mut icons = self.icons.borrow_mut();
        let slot = if open { 0 } else { 1 };
        if icons[slot].is_invalid() {
            icons[slot] = make_icon(open);
        }
        icons[slot]
    }
}

impl ITfLangBarItem_Impl for LangBarButton_Impl {
    fn GetInfo(&self, pinfo: *mut TF_LANGBARITEMINFO) -> Result<()> {
        crate::alog!("langbar: GetInfo queried");
        if pinfo.is_null() {
            return Err(E_INVALIDARG.into());
        }
        // SAFETY: out-pointer null-checked above; writes one valid TF_LANGBARITEMINFO.
        unsafe {
            (*pinfo).clsidService = crate::CLSID_AVROKEYBOARD;
            (*pinfo).guidItem = GUID_LBI_INPUTMODE;
            (*pinfo).dwStyle = TF_LBI_STYLE_BTN_BUTTON | TF_LBI_STYLE_SHOWNINTRAY;
            (*pinfo).ulSort = SORT_ORDER;
            (*pinfo).szDescription = wide_desc();
        }
        Ok(())
    }

    fn GetStatus(&self) -> Result<u32> {
        crate::alog!("langbar: GetStatus queried");
        Ok(self.status.get())
    }

    fn Show(&self, fshow: BOOL) -> Result<()> {
        crate::alog!("langbar: Show({})", fshow.as_bool());
        let mut st = self.status.get();
        let before = st;
        if fshow.as_bool() {
            st &= !TF_LBI_STATUS_HIDDEN;
        } else {
            st |= TF_LBI_STATUS_HIDDEN;
        }
        if st != before {
            self.status.set(st);
            self.notify(TF_LBI_STATUS);
        }
        Ok(())
    }

    fn GetTooltipString(&self) -> Result<BSTR> {
        // SAFETY: `svc` points at the TextService_Impl that created this child object; the child is kept alive by the service's IUnknown hold and TSF invokes it only on the service's apartment thread while that pointer is valid (see the constructor that received it).
        let svc = unsafe { &*self.svc };
        let tip = if svc.is_compartment_open() {
            "Avro Keyboard - Bangla (click for Latin)"
        } else {
            "Avro Keyboard - Latin (click for Bangla)"
        };
        Ok(BSTR::from(tip))
    }
}

impl ITfLangBarItemButton_Impl for LangBarButton_Impl {
    fn OnClick(&self, click: TfLBIClick, _pt: &POINT, _prcarea: *const RECT) -> Result<()> {
        if click == TF_LBI_CLK_LEFT {
            // Toggle the OPENCLOSE compartment (single-sourced state); the
            // sink change updates the icon via notify below.
            // SAFETY: `svc` points at the TextService_Impl that created this child object; the child is kept alive by the service's IUnknown hold and TSF invokes it only on the service's apartment thread while that pointer is valid (see the constructor that received it).
            let svc = unsafe { &*self.svc };
            svc.toggle_openclose();
            self.notify(TF_LBI_ICON | TF_LBI_STATUS);
            crate::alog!("langbar: click toggled compartment");
        }
        Ok(()) // right-click: no menu (InitMenu is empty by design)
    }

    fn InitMenu(&self, _pmenu: windows::core::Ref<ITfMenu>) -> Result<()> {
        Ok(()) // no menu - left-click toggles, nothing else to offer
    }

    fn OnMenuSelect(&self, _wid: u32) -> Result<()> {
        Ok(())
    }

    fn GetIcon(&self) -> Result<HICON> {
        crate::alog!("langbar: GetIcon queried");
        // SAFETY: `svc` points at the TextService_Impl that created this child object; the child is kept alive by the service's IUnknown hold and TSF invokes it only on the service's apartment thread while that pointer is valid (see the constructor that received it).
        let svc = unsafe { &*self.svc };
        let h = self.icon_for(svc.is_compartment_open());
        if h.is_invalid() {
            return Err(E_INVALIDARG.into());
        }
        Ok(h)
    }

    fn GetText(&self) -> Result<BSTR> {
        // SAFETY: `svc` points at the TextService_Impl that created this child object; the child is kept alive by the service's IUnknown hold and TSF invokes it only on the service's apartment thread while that pointer is valid (see the constructor that received it).
        let svc = unsafe { &*self.svc };
        Ok(BSTR::from(if svc.is_compartment_open() {
            "বাংলা"
        } else {
            "English"
        }))
    }
}

impl ITfSource_Impl for LangBarButton_Impl {
    fn AdviseSink(
        &self,
        riid: *const GUID,
        punk: windows::core::Ref<windows::core::IUnknown>,
    ) -> Result<u32> {
        // SAFETY: caller-supplied pointer, null-checked before the dereference (COM contract).
        let want_sink =
            unsafe { !riid.is_null() && *riid == <ITfLangBarItemSink as Interface>::IID };
        if !want_sink {
            return Err(E_INVALIDARG.into());
        }
        if self.sink.borrow().is_some() {
            return Err(E_INVALIDARG.into()); // single sink, already taken
        }
        let unk = punk.cloned().ok_or_else(|| E_INVALIDARG.into());
        let unk: windows::core::IUnknown = match unk {
            Ok(u) => u,
            Err(e) => return Err(e),
        };
        let sink: ITfLangBarItemSink = unk.cast()?;
        *self.sink.borrow_mut() = Some(sink);
        Ok(SINK_COOKIE)
    }

    fn UnadviseSink(&self, dwcookie: u32) -> Result<()> {
        if dwcookie != SINK_COOKIE || self.sink.borrow().is_none() {
            return Err(E_INVALIDARG.into());
        }
        *self.sink.borrow_mut() = None;
        Ok(())
    }
}

/// Owns the button object for AddItem/RemoveItem (service keeps it alive
/// across Activate/Deactivate like the UILess handle). Cloneable: ComObject
/// is ref-counted, so a clone keeps the button alive past a RefCell borrow
/// (see `refresh_langbar_icon`).
#[derive(Clone)]
pub(crate) struct LangBarButtonHandle {
    obj: windows::core::ComObject<LangBarButton>,
}

impl LangBarButtonHandle {
    pub(crate) fn new(button: LangBarButton) -> Self {
        Self {
            obj: button.into_object(),
        }
    }

    pub(crate) fn item(&self) -> ITfLangBarItem {
        self.obj.to_interface::<ITfLangBarItem>()
    }

    pub(crate) fn refresh(&self) {
        self.obj.refresh();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn description_fits_32_units() {
        let d = wide_desc();
        let s = String::from_utf16(&d).unwrap();
        assert_eq!(s.trim_end_matches('\0'), "Avro Keyboard");
    }

    #[test]
    fn icons_build() {
        // GDI smoke test: both state icons must be real icons. Headless-safe
        // (CreateCompatibleDC works without a display).
        for open in [true, false] {
            let h = make_icon(open);
            assert!(!h.is_invalid());
            unsafe {
                let _ = DestroyIcon(h);
            }
        }
    }

    #[test]
    fn icons_carry_state_bg_color() {
        // The dot background must be the STATE color (Avro red open, slate
        // closed). NOTE: 32bpp bitmaps store B,G,R byte order, so the
        // expected u32 is the R/B-swapped COLORREF.
        for (open, bg) in [(true, 0x00D0_2C28u32), (false, 0x0060_6060u32)] {
            let h = make_icon(open);
            assert!(!h.is_invalid());
            unsafe {
                let mut info: ICONINFO = std::mem::zeroed();
                windows::Win32::UI::WindowsAndMessaging::GetIconInfo(h, &mut info).unwrap();
                let mut bits = [0u32; 256];
                let got = windows::Win32::Graphics::Gdi::GetBitmapBits(
                    info.hbmColor,
                    (bits.len() * 4) as i32,
                    bits.as_mut_ptr() as *mut core::ffi::c_void,
                );
                assert_eq!(got, (bits.len() * 4) as i32);
                let n = bits.iter().filter(|px| (*px & 0x00FF_FFFF) == bg).count();
                let white = bits
                    .iter()
                    .filter(|px| (*px & 0x00FF_FFFF) == 0x00FF_FFFF)
                    .count();
                let black = bits.iter().filter(|px| (*px & 0x00FF_FFFF) == 0).count();
                let _ = DeleteObject(info.hbmColor.into());
                let _ = DeleteObject(info.hbmMask.into());
                let _ = DestroyIcon(h);
                assert!(
                    n > 40,
                    "open={open}: bg={n} white={white} black={black}, want bg > 40"
                );
            }
        }
    }
}

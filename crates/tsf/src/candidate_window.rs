//! The candidate window — raw Win32 in the DLL (CorvusSKK pattern):
//! `WS_POPUP` + `WS_EX_TOPMOST|WS_EX_NOACTIVATE|WS_EX_TOOLWINDOW`,
//! `CS_SAVEBITS` (no `CS_IME`/`CS_DROPSHADOW`), created once per
//! `TextService` on the host UI thread. Presentation only — the semantic
//! layer (list contents, selection order, persistence) lives in the engine.

use std::cell::{Cell, RefCell};
use std::sync::{Mutex, Once, OnceLock};

use windows::core::{implement, ComObject, ComObjectInner, Interface, Result, BOOL, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
};
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_CLOAKED,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DWM_WINDOW_CORNER_PREFERENCE,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, ClientToScreen, CreateFontW, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint,
    FillRect, GetDC, GetMonitorInfoW, GetTextExtentPoint32W, InvalidateRect, MonitorFromRect,
    ReleaseDC, SelectObject, SetBkMode, SetTextColor, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS,
    DEFAULT_CHARSET, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_SINGLELINE, DT_VCENTER, HDC, HFONT,
    MONITORINFO, MONITOR_DEFAULTTONEAREST, OUT_DEFAULT_PRECIS, PAINTSTRUCT, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleFileNameW;
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{AccessibleObjectFromWindow, IAccessible};
use windows::Win32::UI::Accessibility::{
    NotifyWinEvent, SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetCapture, ReleaseCapture, SetCapture};
use windows::Win32::UI::Shell::{
    FrameworkInputPane, IFrameworkInputPane, IFrameworkInputPaneHandler,
    IFrameworkInputPaneHandler_Impl,
};
use windows::Win32::UI::TextServices::ITfTextInputProcessorEx;
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    GetClientRect, GetCursorPos, GetForegroundWindow, GetGUIThreadInfo, GetSystemMetrics,
    GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId, IsWindow, IsWindowVisible,
    PostMessageW, RegisterClassExW, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, TrackPopupMenu, CHILDID_SELF, CS_SAVEBITS, CW_USEDEFAULT, EVENT_OBJECT_IME_CHANGE,
    EVENT_OBJECT_IME_HIDE, EVENT_OBJECT_IME_SHOW, EVENT_SYSTEM_FOREGROUND, GUITHREADINFO,
    GWLP_HWNDPARENT, GWLP_USERDATA, HTCLIENT, HWND_TOPMOST, MA_NOACTIVATE, MENU_ITEM_FLAGS,
    OBJID_CARET, OBJID_CLIENT, SM_CXSCREEN, SM_CYSCREEN, SPI_GETWORKAREA, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_HIDE,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    TRACK_POPUP_MENU_FLAGS, WINEVENT_OUTOFCONTEXT, WM_APP, WM_CAPTURECHANGED, WM_DESTROY,
    WM_DPICHANGED, WM_DWMCOLORIZATIONCOLORCHANGED, WM_ERASEBKGND, WM_GETOBJECT, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_MOVE, WM_NCHITTEST, WM_NULL, WM_PAINT,
    WM_RBUTTONUP, WM_SETTINGCHANGE, WM_SIZE, WM_THEMECHANGED, WNDCLASSEXW, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

/// Page capacity: at most 8 visible rows; 0-1 items collapse the list.
/// Deliberate divergence from classic `UpdateListHeight`, whose count+1
/// padding row rendered as a permanently empty row.
pub(crate) fn visible_row_count(item_count: usize) -> usize {
    if item_count > 1 {
        item_count.min(8)
    } else {
        0
    }
}

const CLASS_NAME: &str = "AvroKeyboardCandidateW";

struct WindowState {
    items: Vec<String>,
    selected: usize,
    /// First visible candidate index (long lists show at most
    /// `visible_row_count` rows; the view follows the selection).
    view_start: usize,
    /// UTF-16 buffers for drawing (encoded once per update).
    items_utf16: Vec<Vec<u16>>,
    english_utf16: Vec<u16>,
    row_h: i32,
    caption_h: i32,
    font: HFONT,
    font_caption: HFONT,
    width: i32,
    /// DPI the metrics/fonts were built for (WM_DPICHANGED rebuilds them).
    dpi: u32,
    /// Caption row visibility: None-caption (Latin preedit hosts) hides
    /// the top line entirely.
    show_caption: bool,
    /// Resolved colors (system dark/light + accent, or high contrast).
    /// Re-resolved on every WM_SETTINGCHANGE (lParam is never trusted),
    /// WM_DWMCOLORIZATIONCOLORCHANGED and WM_THEMECHANGED (HC toggle).
    palette: crate::theme::Palette,
    /// Owning service — also the source of the live touch-keyboard rect for
    /// work-area shrinking.
    svc: *const crate::service::TextService_Impl,
    /// Touch-keyboard (InputPane) advise, while the window lives: the pane
    /// renders in a band ABOVE all apps and without this our window can end
    /// up underneath the TKB. Best-effort (absent without touch hardware).
    input_pane: Option<InputPaneAdvise>,
    /// UIA snapshot (items + selection + geometry), refreshed by `update()`
    /// on the UI thread and cloned by UIA providers on client threads.
    /// Mutex makes the cross-thread read sound (see uia.rs).
    uia: Mutex<crate::uia::UiaSnapshot>,
}

/// Read the live UIA snapshot for a window (any thread). None = window
/// gone (providers then report removed).
pub(crate) fn uia_snapshot(hwnd: HWND) -> Option<crate::uia::UiaSnapshot> {
    // SAFETY: GWLP_USERDATA holds the Box::into_raw WindowState set at window creation and leaked at WM_DESTROY (issue #104 — never freed); a non-null read always dereferences a valid allocation.
    unsafe {
        let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
        if p == 0 {
            return None;
        }
        Some(
            (&*(p as *const WindowState))
                .uia
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone(),
        )
    }
}

/// Service pointer for assistive-tech-initiated selection (the
/// SelectionItem provider routes through the atomic pending slot, never
/// sessions). Null when the window is gone.
pub(crate) fn uia_service(hwnd: HWND) -> Option<*const crate::service::TextService_Impl> {
    // SAFETY: GWLP_USERDATA holds the Box::into_raw WindowState set at window creation and leaked at WM_DESTROY (issue #104 — never freed); a non-null read always dereferences a valid allocation.
    unsafe {
        let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
        if p == 0 {
            return None;
        }
        Some((&*(p as *const WindowState)).svc)
    }
}

/// `IFrameworkInputPane` advise handle: the handler stores the TKB screen
/// rect on the service; the pane + handler are kept alive exactly as long
/// as the window (unadvised at WM_DESTROY).
struct InputPaneAdvise {
    pane: IFrameworkInputPane,
    cookie: u32,
    _handler: ComObject<InputPaneHandler>,
}

#[implement(IFrameworkInputPaneHandler)]
struct InputPaneHandler {
    svc: *const crate::service::TextService_Impl,
    #[allow(dead_code)]
    keep_alive: windows::core::IUnknown,
}

impl IFrameworkInputPaneHandler_Impl for InputPaneHandler_Impl {
    fn Showing(&self, prcinputpanescreenlocation: *const RECT, _ensure: BOOL) -> Result<()> {
        // SAFETY: `svc` points at the TextService_Impl that created this child object; the child is kept alive by the service's IUnknown hold and TSF invokes it only on the service's apartment thread while that pointer is valid (see the constructor that received it).
        let svc = unsafe { &*self.svc };
        let rect = unsafe {
            if prcinputpanescreenlocation.is_null() {
                None
            } else {
                Some(*prcinputpanescreenlocation)
            }
        };
        svc.set_tkb_rect(rect);
        crate::alog!(
            "tkb: Showing -> {:?}",
            rect.map(|r| (r.left, r.top, r.right, r.bottom))
        );
        // Snap the live window above the keyboard right now (no-op with no
        // active word — the rect is stored for the next word anyway).
        svc.refresh_candidate_window();
        Ok(())
    }

    fn Hiding(&self, _ensure: BOOL) -> Result<()> {
        // SAFETY: `svc` points at the TextService_Impl that created this child object; the child is kept alive by the service's IUnknown hold and TSF invokes it only on the service's apartment thread while that pointer is valid (see the constructor that received it).
        let svc = unsafe { &*self.svc };
        svc.set_tkb_rect(None);
        crate::alog!("tkb: Hiding");
        svc.refresh_candidate_window();
        Ok(())
    }
}

/// Advise the touch-keyboard InputPane for this window (best effort —
/// without touch hardware the pane exists but never fires).
// SAFETY: called during Activate with the just-created service pointer still alive; only creates/advises COM objects (best-effort: failures map to None).
unsafe fn advise_input_pane(
    hwnd: HWND,
    svc: *const crate::service::TextService_Impl,
) -> Option<InputPaneAdvise> {
    use windows::core::ComObjectInterface;
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    let pane: IFrameworkInputPane =
        CoCreateInstance(&FrameworkInputPane, None, CLSCTX_INPROC_SERVER).ok()?;
    // SAFETY: `svc` points at the TextService_Impl that created this child object; the child is kept alive by the service's IUnknown hold and TSF invokes it only on the service's apartment thread while that pointer is valid (see the constructor that received it).
    let svc_ref = unsafe { &*svc };
    let iface: windows::core::InterfaceRef<'_, ITfTextInputProcessorEx> =
        svc_ref.as_interface_ref();
    let strong: windows::core::IUnknown = iface.to_owned().cast().ok()?;
    let handler = InputPaneHandler {
        svc,
        keep_alive: strong,
    };
    let handle = handler.into_object();
    let cookie = pane
        .AdviseWithHWND(hwnd, &handle.to_interface::<IFrameworkInputPaneHandler>())
        .ok()?;
    crate::alog!("tkb: InputPane advised (cookie={cookie})");
    Some(InputPaneAdvise {
        pane,
        cookie,
        _handler: handle,
    })
}

/// Shrink the placement work area by the touch-keyboard rect. Pure math
/// (unit-tested); the TKB docks at the screen bottom but the overlap test
/// is general.
fn shrink_for_tkb(mut work: RECT, tkb: Option<RECT>) -> RECT {
    let Some(t) = tkb else {
        return work;
    };
    if t.right <= t.left || t.bottom <= t.top {
        return work; // empty rect
    }
    if t.left < work.right && t.right > work.left && t.top < work.bottom && t.bottom > work.top {
        work.bottom = t.top.max(work.top).min(work.bottom);
    }
    work
}

pub(crate) struct CandidateWindow {
    hwnd: HWND,
    /// The owner `set_owner` last logged as unachievable (0 = none). The
    /// readback runs per keystroke while the strip follows the caret, so a
    /// persistently failing owner must log once, not on every call.
    owner_mismatch: Cell<isize>,
}

static CLASS_ONCE: Once = Once::new();

/// Per-load window-class name: the module's load address keeps two copies of
/// this DLL in one process from sharing a class. A class registered by an
/// already-unloaded copy survives while its windows do, and reusing it binds
/// the new window's wndproc to freed code (0xc000041d on the first message).
fn load_unique_name(stem: &str) -> Vec<u16> {
    let base = crate::com::module_handle().0 as usize;
    format!("{stem}_{base:x}")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect()
}

fn candidate_class_name() -> &'static [u16] {
    static NAME: OnceLock<Vec<u16>> = OnceLock::new();
    NAME.get_or_init(|| load_unique_name(CLASS_NAME))
}

// SAFETY: one-time WNDCLASSEXW registration; class_name (a static Vec) outlives RegisterClassExW.
unsafe fn register_class() {
    CLASS_ONCE.call_once(|| unsafe {
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_SAVEBITS,
            lpfnWndProc: Some(wnd_proc),
            hInstance: crate::com::module_handle().into(),
            lpszClassName: PCWSTR(candidate_class_name().as_ptr()),
            // No class background brush: WM_ERASEBKGND returns 1 and WM_PAINT
            // fills the (themed) background fully.
            hbrBackground: Default::default(),
            ..Default::default()
        };
        if RegisterClassExW(&wc) == 0 {
            crate::alog!(
                "candidate window: RegisterClassExW failed err={}",
                std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
            );
        }
    });
}

// SAFETY: OS wndproc for our registered class — GWLP_USERDATA (the WindowState) is set at creation and leaked at WM_DESTROY (issue #104); each arm touches only our own window/objects and never unwraps (COM-callback panic rule).
extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1), // painted fully in WM_PAINT
        WM_PAINT => unsafe { paint(hwnd) },
        // Light-dismiss CHANGE: the OS moves/resizes us on every
        // caret-following keystroke — report it (SampleIME pattern). SHOW
        // stays strictly hidden->visible; HIDE on hide.
        // SAFETY: Win32 call with local in/out buffers and handles owned by this window/object; failures checked or explicitly ignored by design.
        WM_MOVE | WM_SIZE => unsafe {
            if IsWindowVisible(hwnd).as_bool() {
                NotifyWinEvent(
                    EVENT_OBJECT_IME_CHANGE,
                    hwnd,
                    OBJID_CLIENT.0,
                    CHILDID_SELF as i32,
                );
                crate::alog!("a11y: IME_CHANGE");
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        },
        // Mouse candidate selection is DISABLED: requesting edit sessions
        // from inside our own WM_LBUTTONDOWN panicked the host (Rust panic
        // across FFI). Keyboard selection is the supported path; a future
        // mouse path must avoid wndproc-context edit sessions (the UILess
        // host-driven SetSelection in ui_element.rs is the safe shape).
        // HTCLIENT keeps clicks as no-ops instead of passing through to the
        // document under the window.
        WM_NCHITTEST => LRESULT(HTCLIENT as isize),
        // Never activate (WS_EX_NOACTIVATE covers the common paths; this
        // closes the rest).
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        // UIA discovery: hand Assistive Technology our provider tree on
        // request.
        WM_GETOBJECT => crate::uia::return_provider(hwnd, wparam, lparam),
        // The window was dragged to a monitor with a different DPI —
        // rebuild fonts/metrics and take the system-suggested rect.
        WM_DPICHANGED => unsafe { on_dpi_changed(hwnd, wparam, lparam) },
        // Live theme: system dark/light flip, accent change or HC toggle ->
        // re-resolve the palette + repaint. lParam is an arbitrary string
        // pointer supplied by ANY same-desktop process: never dereference it.
        // Re-resolving on every broadcast is cheap and idempotent.
        // SAFETY: Win32 call with local in/out buffers and handles owned by this window/object; lParam is passed through untouched.
        WM_SETTINGCHANGE => unsafe {
            retheme(hwnd);
            DefWindowProcW(hwnd, msg, wparam, lparam)
        },
        // WM_THEMECHANGED is Windows' high-contrast toggle signal — the
        // dark/light/accent messages above do not cover that flag (#180).
        // SAFETY: Win32 call with local in/out buffers and handles owned by this window/object; failures checked or explicitly ignored by design.
        WM_DWMCOLORIZATIONCOLORCHANGED | WM_THEMECHANGED => unsafe {
            retheme(hwnd);
            DefWindowProcW(hwnd, msg, wparam, lparam)
        },
        // SAFETY: GWLP_USERDATA holds the Box::into_raw WindowState set at window creation and leaked at WM_DESTROY (issue #104 — never freed); a non-null read always dereferences a valid allocation.
        WM_DESTROY => unsafe {
            let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
            if p != 0 {
                let state = &mut *(p as *mut WindowState);
                if let Some(adv) = state.input_pane.take() {
                    let _ = adv.pane.Unadvise(adv.cookie);
                    crate::alog!("tkb: InputPane unadvised");
                    drop(adv._handler);
                }
                // Zero GWLP_USERDATA: UIA client threads read it
                // cross-thread (uia_snapshot/uia_service) — after this they
                // see "window gone".
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                // Delete the GDI fonts created in create() (the DPI path
                // deletes/recreates them on change) — this DLL is in-proc,
                // so a leak drains the HOST app's GDI-handle budget.
                let _ = DeleteObject(state.font.into());
                let _ = DeleteObject(state.font_caption.into());
                // LEAK the WindowState box (issue #104): a client thread can
                // read GWLP_USERDATA between our GetWindowLongPtrW read and
                // the zeroing (or race the zeroing entirely) — freeing here
                // made that deref a use-after-free. One small box per
                // Activate is nothing next to the soundness win: the pointer
                // stays valid forever, so a stale non-null read dereferences
                // live memory and only reports a just-destroyed window.
            }
            LRESULT(0)
        },
        // SAFETY: Win32 call with local in/out buffers and handles owned by this window/object; failures checked or explicitly ignored by design.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

// SAFETY: wnd_proc entry: hwnd is our registered-class window and GWLP_USERDATA holds the Box::into_raw WindowState (set at creation, leaked at WM_DESTROY per issue #104); every call uses that hwnd/state pair.
unsafe fn paint(hwnd: HWND) -> LRESULT {
    let p = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) };
    if p == 0 {
        return LRESULT(0);
    }
    // SAFETY: GWLP_USERDATA holds the Box::into_raw WindowState set at window creation and leaked at WM_DESTROY (issue #104 — never freed); a non-null read always dereferences a valid allocation.
    let state = unsafe { &*(p as *const WindowState) };
    let pal = &state.palette;
    let mut ps = PAINTSTRUCT::default();
    // SAFETY: Win32 call with local in/out buffers and handles owned by this window/object; failures checked or explicitly ignored by design.
    let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
    unsafe {
        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        // Opaque themed background: GDI cannot write transparency, so an
        // acrylic look would ghost stale pixels (needs layered/DComposition).
        let bg = CreateSolidBrush(pal.bg);
        FillRect(hdc, &rc, bg);
        let _ = DeleteObject(bg.into());

        SetBkMode(hdc, TRANSPARENT);

        // Caption row (only when the service supplies one — Latin-preedit
        // hosts hide it): English buffer, or the live shaped Bengali
        // preview. A 1px theme separator divides it from the list.
        let cap_h = if state.show_caption {
            state.caption_h
        } else {
            0
        };
        if state.show_caption {
            let old_cap = SelectObject(hdc, state.font_caption.into());
            SetTextColor(hdc, pal.caption_text);
            let mut cap_rect = rc;
            cap_rect.bottom = cap_rect.top + state.caption_h;
            cap_rect.left += 6;
            let mut cap_buf = state.english_utf16.clone();
            if !cap_buf.is_empty() {
                DrawTextW(
                    hdc,
                    &mut cap_buf,
                    &mut cap_rect,
                    DT_SINGLELINE | DT_LEFT | DT_VCENTER | DT_END_ELLIPSIS,
                );
            }
            let _ = SelectObject(hdc, old_cap);
            let sep = CreateSolidBrush(pal.separator);
            let sep_rect = RECT {
                left: 0,
                top: rc.top + state.caption_h - 1,
                right: rc.right,
                bottom: rc.top + state.caption_h,
            };
            FillRect(hdc, &sep_rect, sep);
            let _ = DeleteObject(sep.into());
        }

        // Item rows: the visible page only (long lists scroll with the
        // selection; PageUp/PageDown page it).
        let old_font = SelectObject(hdc, state.font.into());
        let rows = visible_row_count(state.items.len());
        let view_end = state.items.len().min(state.view_start + rows);
        for i in state.view_start..view_end {
            let vi = i - state.view_start;
            let mut row = rc;
            row.top = rc.top + cap_h + state.row_h * vi as i32;
            row.bottom = row.top + state.row_h;
            let is_selected = i == state.selected;

            // Accent selection pill: curvature matched to the parent window
            // (DWMWCP_ROUND nominal 8px, DPI-scaled, minus the uniform 3px
            // inset). Antialiased via GDI+; flat fill only as the fallback.
            if is_selected {
                let inset = scaled(state.dpi, 3);
                let radius = (scaled(state.dpi, 8) - inset).max(2);
                let mut sel = row;
                sel.left += inset;
                sel.right -= inset;
                sel.top += inset;
                sel.bottom -= inset;
                if !fill_rounded_selection(hdc, sel, pal.selection, radius) {
                    // GDI+ unavailable (never on 1809+): flat fill keeps the
                    // row highlighted.
                    let brush = CreateSolidBrush(pal.selection);
                    FillRect(hdc, &sel, brush);
                    let _ = DeleteObject(brush.into());
                }
            }

            // Number badge column (classic parity; non-interactive — mouse
            // selection is disabled). On the selected row it draws in the
            // auto-contrast text so it stays readable on the pill.
            let badge_w = scaled(state.dpi, 14);
            let mut badge = row;
            badge.left += scaled(state.dpi, 5);
            badge.right = badge.left + badge_w;
            let badge_label: Vec<u16> = format!("{}.", i + 1)
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let mut badge_buf = badge_label;
            badge_buf.pop(); // DrawTextW wants no forced NUL
            let old_badge_font = SelectObject(hdc, state.font_caption.into());
            SetTextColor(
                hdc,
                if is_selected {
                    pal.selection_text
                } else {
                    pal.badge_text
                },
            );
            DrawTextW(
                hdc,
                &mut badge_buf,
                &mut badge,
                DT_SINGLELINE | DT_LEFT | DT_VCENTER,
            );
            let _ = SelectObject(hdc, old_badge_font);

            SetTextColor(
                hdc,
                if is_selected {
                    pal.selection_text
                } else {
                    pal.item_text
                },
            );
            let mut item = row;
            item.left += scaled(state.dpi, 5) + badge_w + scaled(state.dpi, 4);
            item.right -= scaled(state.dpi, 8);
            let mut buf = state.items_utf16[i].clone();
            if !buf.is_empty() {
                DrawTextW(
                    hdc,
                    &mut buf,
                    &mut item,
                    DT_SINGLELINE | DT_LEFT | DT_VCENTER | DT_END_ELLIPSIS,
                );
            }
        }
        let _ = SelectObject(hdc, old_font);
        let _ = EndPaint(hwnd, &ps);
    }
    LRESULT(0)
}

fn scaled(dpi: u32, px: i32) -> i32 {
    (i64::from(px) * i64::from(dpi) / 96) as i32
}

/// Antialiased selection fill via GDI+ (`SmoothingModeAntiAlias`) — flat
/// C API, no WinRT. Radius is DPI-scaled from the parent window's outer
/// rounding minus our inset, so the highlight never draws half-circles at
/// the list edges.
// SAFETY: pure GDI/GDI+ drawing with caller-owned hdc/rect; GDI+ is started exactly once (GdiplusStartup token checked) before any call.
unsafe fn fill_rounded_selection(hdc: HDC, rect: RECT, color: COLORREF, radius: i32) -> bool {
    static GDIPLUS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*GDIPLUS.get_or_init(|| unsafe {
        let input = windows::Win32::Graphics::GdiPlus::GdiplusStartupInput {
            GdiplusVersion: 1,
            DebugEventCallback: 0,
            SuppressBackgroundThread: windows::core::BOOL(0),
            SuppressExternalCodecs: windows::core::BOOL(0),
        };
        let mut token = 0usize;
        windows::Win32::Graphics::GdiPlus::GdiplusStartup(&mut token, &input, std::ptr::null_mut())
            .0
            == 0
    }) {
        return false;
    }
    unsafe {
        use windows::Win32::Graphics::GdiPlus::{
            FillModeAlternate, GdipAddPathArc, GdipCreateFromHDC, GdipCreatePath,
            GdipCreateSolidFill, GdipDeleteBrush, GdipDeleteGraphics, GdipDeletePath, GdipFillPath,
            GdipSetSmoothingMode, GpBrush, GpGraphics, GpPath, GpSolidFill, SmoothingModeAntiAlias,
        };
        let mut graphics: *mut GpGraphics = std::ptr::null_mut();
        if GdipCreateFromHDC(hdc, &mut graphics).0 != 0 || graphics.is_null() {
            return false;
        }
        let mut path: *mut GpPath = std::ptr::null_mut();
        if GdipCreatePath(FillModeAlternate, &mut path).0 != 0 || path.is_null() {
            GdipDeleteGraphics(graphics);
            return false;
        }
        let d = (2 * radius).max(2) as f32;
        let x = rect.left as f32;
        let y = rect.top as f32;
        let w = (rect.right - rect.left) as f32;
        let h = (rect.bottom - rect.top) as f32;
        let d = d.min(w).min(h); // degenerate rects collapse to a flat fill
                                 // Rounded rect = four arcs joined by the path's implicit lines.
        let _ = GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
        let _ = GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
        let _ = GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
        let _ = GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
        let mut brush: *mut GpSolidFill = std::ptr::null_mut();
        // GDI+ takes true ARGB (0xAARRGGBB), not COLORREF (0x00BBGGRR).
        let argb = 0xFF00_0000u32
            | ((color.0 & 0xFF) << 16)
            | (color.0 & 0xFF00)
            | ((color.0 >> 16) & 0xFF);
        let filled = if GdipCreateSolidFill(argb, &mut brush).0 == 0 && !brush.is_null() {
            let _ = GdipSetSmoothingMode(graphics, SmoothingModeAntiAlias);
            let drawn = GdipFillPath(graphics, brush as *mut GpBrush, path).0 == 0;
            GdipDeleteBrush(brush as *mut GpBrush);
            drawn
        } else {
            false
        };
        GdipDeletePath(path);
        GdipDeleteGraphics(graphics);
        filled
    }
}
/// Re-theme: re-resolve the palette from live system state and repaint.
/// (WM_DPICHANGED instead rebuilds fonts + metrics from wParam HIWORD /
/// lParam RECT and takes the system-suggested rect.)
// SAFETY: same hwnd/GWLP_USERDATA contract as paint; writes theme colors through the live state pointer on the UI thread.
unsafe fn retheme(hwnd: HWND) {
    let p = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) };
    if p == 0 {
        return;
    }
    // SAFETY: Win32 call with local in/out buffers and handles owned by this window/object; failures checked or explicitly ignored by design.
    let state = unsafe { &mut *(p as *mut WindowState) };
    state.palette = crate::theme::Palette::system();
    // SAFETY: Win32 call with local in/out buffers and handles owned by this window/object; failures checked or explicitly ignored by design.
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

// SAFETY: WM_DPICHANGED handler: lparam carries the OS-provided suggestion RECT valid for the duration of the call; uses our own hwnd/state pair.
unsafe fn on_dpi_changed(hwnd: HWND, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
        if p == 0 {
            return LRESULT(0);
        }
        let state = &mut *(p as *mut WindowState);
        let new_dpi = (wparam.0 as u32 >> 16) & 0xFFFF;
        if new_dpi == 0 || new_dpi == state.dpi {
            return LRESULT(0);
        }
        let _ = DeleteObject(state.font.into());
        let _ = DeleteObject(state.font_caption.into());
        state.dpi = new_dpi;
        state.row_h = scaled(new_dpi, 22);
        state.caption_h = scaled(new_dpi, 16);
        state.font = make_font(new_dpi, 12);
        state.font_caption = make_font(new_dpi, 10);
        state.width = scaled(new_dpi, 300); // update() re-measures on next refresh
        let suggested = lparam.0 as *const RECT;
        if !suggested.is_null() {
            let rc = &*suggested;
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                rc.left,
                rc.top,
                rc.right - rc.left,
                rc.bottom - rc.top,
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
        }
        let _ = InvalidateRect(Some(hwnd), None, true);
        LRESULT(0)
    }
}

// SAFETY: pure GDI font creation from local parameters; no pointer outlives the call.
unsafe fn make_font(dpi: u32, size96: i32) -> HFONT {
    let face: Vec<u16> = "Nirmala UI\0".encode_utf16().collect();
    unsafe {
        CreateFontW(
            -scaled(dpi, size96), // negative = character height
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            DEFAULT_CHARSET, // mapper picks the Bengali-capable face
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            0,
            PCWSTR(face.as_ptr()),
        )
    }
}

/// Create a hidden popup, owned by `owner` when it is non-null.
///
/// The owned creation is the intended path: an owner keeps the popup above
/// its host and ties the popup's lifetime to it. When it fails, retry ONCE
/// unowned and log the degraded state - an unowned top-level popup is
/// shell-cloaked in UWP hosts, so it is a last resort, not an equivalent.
/// `label` names the window in the log.
///
/// # Safety
/// The class `name` names must already be registered on this thread.
unsafe fn create_popup(
    label: &str,
    name: &[u16],
    width: i32,
    height: i32,
    owner: HWND,
) -> Option<HWND> {
    // SAFETY: class registered by the caller on this thread; every creation
    // parameter is a local or a 'static value.
    let attempt = |owner: Option<HWND>| unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            PCWSTR(name.as_ptr()),
            None,
            WS_POPUP,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            width,
            height,
            owner,
            None,
            None,
            None,
        )
    };
    let owner_arg = if owner.0.is_null() { None } else { Some(owner) };
    if owner_arg.is_none() {
        crate::alog!("{label}: created UNOWNED (no in-process owner) - shell-cloaked in UWP hosts");
    }
    match attempt(owner_arg) {
        Ok(hwnd) => Some(hwnd),
        Err(err) if owner_arg.is_some() => {
            crate::alog!(
                "{label}: CreateWindowExW with owner failed hr={:?}; retrying unowned (degraded: shell-cloaked in UWP hosts)",
                err.code()
            );
            match attempt(None) {
                Ok(hwnd) => Some(hwnd),
                Err(err) => {
                    crate::alog!(
                        "{label}: CreateWindowExW unowned failed hr={:?}",
                        err.code()
                    );
                    None
                }
            }
        }
        Err(err) => {
            crate::alog!("{label}: CreateWindowExW failed hr={:?}", err.code());
            None
        }
    }
}

impl CandidateWindow {
    /// Create the (hidden) window. Called on each `Activate` (paired with
    /// destroy-on-`Deactivate` in service.rs), on the host UI thread.
    pub(crate) fn create(
        svc: *const crate::service::TextService_Impl,
        owner: HWND,
    ) -> Option<Self> {
        // SAFETY: window creation on the current thread with the class registered above; creation parameters are locals.
        unsafe {
            register_class();
            let hwnd = create_popup("candidate window", candidate_class_name(), 320, 240, owner)?;
            let dpi = GetDpiForWindow(hwnd);
            let state = Box::new(WindowState {
                items: Vec::new(),
                selected: 0,
                view_start: 0,
                items_utf16: Vec::new(),
                english_utf16: Vec::new(),
                row_h: scaled(dpi, 22),
                caption_h: scaled(dpi, 16),
                show_caption: true,
                font: make_font(dpi, 13),
                font_caption: make_font(dpi, 10),
                width: scaled(dpi, 300),
                dpi,
                palette: crate::theme::Palette::system(),
                svc,
                input_pane: advise_input_pane(hwnd, svc),
                uia: Mutex::new(crate::uia::UiaSnapshot::default()),
            });
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(state) as isize);
            // DWM probes (call-and-probe): rounded corners and no border on
            // Windows 11 (22000+); E_INVALIDARG elsewhere keeps the Win10
            // square look — never version-gate.
            let round = DWMWCP_ROUND;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                &round as *const _ as *const core::ffi::c_void,
                std::mem::size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
            );
            let no_border: u32 = 0xFFFF_FFFE; // DWMWA_COLOR_NONE
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_BORDER_COLOR,
                &no_border as *const u32 as *const core::ffi::c_void,
                std::mem::size_of::<u32>() as u32,
            );
            Some(Self {
                hwnd,
                owner_mismatch: Cell::new(0),
            })
        }
    }

    /// Snapshot new contents, adjust the visible page so the selection is
    /// on screen, resize, and repaint. Never activates. `caption = None`
    /// (Latin-preedit hosts) hides the top line entirely — the list starts
    /// at the window top; `Some(text)` shows the compact caption + a 1px
    /// separator. `predicting`: the list holds next-word predictions, not
    /// conversions of the word being typed (sets the UIA AutomationId).
    pub(crate) fn update(
        &self,
        items: &[String],
        selected: Option<usize>,
        caption: Option<&str>,
        predicting: bool,
    ) {
        // SAFETY: GWLP_USERDATA holds the Box::into_raw WindowState set at window creation and leaked at WM_DESTROY (issue #104 — never freed); a non-null read always dereferences a valid allocation.
        unsafe {
            let p = GetWindowLongPtrW(self.hwnd, GWLP_USERDATA);
            if p == 0 {
                return;
            }
            let state = &mut *(p as *mut WindowState);
            state.items_utf16 = items.iter().map(|s| s.encode_utf16().collect()).collect();
            state.items = items.to_vec();
            let new_sel = selected.unwrap_or(0);
            // Selection-change detection for the UIA ElementSelected event
            // (compared before overwrite).
            let sel_changed = new_sel != state.selected;
            state.selected = new_sel;
            state.show_caption = caption.is_some();
            state.english_utf16 = caption
                .map(|s| s.encode_utf16().collect())
                .unwrap_or_default();

            // View follow: keep the selected row on screen. Page size is the
            // visible row count (min 1 so the math holds even collapsed).
            let rows = visible_row_count(state.items.len()).max(1);
            if state.selected < state.view_start {
                state.view_start = state.selected;
            } else if state.selected >= state.view_start + rows {
                state.view_start = state.selected + 1 - rows;
            }
            if state.view_start >= state.items.len() {
                state.view_start = state.items.len().saturating_sub(1);
            }

            // Width: widest item (measured), clamped to sane bounds.
            let hdc = GetDC(Some(self.hwnd));
            let old = SelectObject(hdc, state.font.into());
            let mut max_w = 0i32;
            for buf in &state.items_utf16 {
                let mut size = SIZE::default();
                if GetTextExtentPoint32W(hdc, buf, &mut size).as_bool() {
                    max_w = max_w.max(size.cx);
                }
            }
            let _ = SelectObject(hdc, old);
            ReleaseDC(Some(self.hwnd), hdc);
            let dpi = GetDpiForWindow(self.hwnd);
            let min_w = scaled(dpi, 190);
            let max_w_px = scaled(dpi, 420);
            state.width = (max_w + scaled(dpi, 16)).clamp(min_w, max_w_px);

            let rows = visible_row_count(state.items.len());
            let cap_h = if state.show_caption {
                state.caption_h
            } else {
                0
            };
            // ALWAYS resize, even collapsed: with 0-1 candidates the window
            // must shrink to the caption row (classic UpdateListHeight).
            // In-place (SWP_NOMOVE): MoveWindow(0,0) teleported the window
            // to the origin every keystroke — the flicker source.
            let _ = SetWindowPos(
                self.hwnd,
                None,
                0,
                0,
                state.width,
                cap_h + state.row_h * rows as i32,
                SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOZORDER,
            );
            // Refresh the UIA snapshot (UI thread) and announce a selection
            // change — only when the selection moved and the window is
            // showing (no per-keystroke re-announce while typing).
            *state.uia.lock().unwrap_or_else(|e| e.into_inner()) = crate::uia::UiaSnapshot {
                items: state.items.clone(),
                selected: state.selected,
                row_h: state.row_h,
                caption_h: if state.show_caption {
                    state.caption_h
                } else {
                    0
                },
                width: state.width,
                predicting,
            };
            if sel_changed && !state.items.is_empty() && IsWindowVisible(self.hwnd).as_bool() {
                crate::uia::raise_selected(self.hwnd, state.selected);
            }
            let _ = InvalidateRect(Some(self.hwnd), None, true);
        }
    }

    /// Own the popup to the host's top-level window (weasel sets the
    /// active-view window as owner): keeps us above the host, minimizes
    /// with it, and stops alt-tab weirdness of an ownerless popup. No-op
    /// when the owner is unchanged.
    ///
    /// The owner is set at creation; this adjusts it at runtime. The
    /// SetWindowLongPtrW return value cannot prove success (it is the
    /// PREVIOUS value, and 0 means both "failed" and "was unowned"), so the
    /// result is read back and compared with the request instead.
    ///
    /// A null `owner` is a deliberate no-op that KEEPS the current owner: it
    /// means "no in-process owner is known right now", and an ownerless
    /// popup is shell-cloaked in UWP hosts - the bug ownership exists to fix.
    pub(crate) fn set_owner(&self, owner: HWND) {
        if owner.0.is_null() {
            return;
        }
        // SAFETY: plain Win32 handle queries and a GWLP_HWNDPARENT read/write;
        // the caller (popup_owner) only passes in-process owners. Handles are
        // raw values, so the calls are safe on any HWND value - the liveness
        // check below is best-effort (a window can die right after it, and
        // HWNDs are reused), not a guarantee.
        unsafe {
            // The window can die under us: an owned window is destroyed with
            // its owner, and this runs per keystroke while the strip follows
            // the caret. Do not touch a handle that is already gone.
            if !IsWindow(Some(self.hwnd)).as_bool() || !IsWindow(Some(owner)).as_bool() {
                return;
            }
            let current = GetWindowLongPtrW(self.hwnd, GWLP_HWNDPARENT);
            if current == owner.0 as isize {
                return;
            }
            let _ = SetWindowLongPtrW(self.hwnd, GWLP_HWNDPARENT, owner.0 as isize);
            let actual = GetWindowLongPtrW(self.hwnd, GWLP_HWNDPARENT);
            if actual == owner.0 as isize {
                self.owner_mismatch.set(0);
            } else if self.owner_mismatch.get() != owner.0 as isize {
                self.owner_mismatch.set(owner.0 as isize);
                crate::alog!(
                    "cand: set_owner requested=0x{:X} actual=0x{:X}",
                    owner.0 as usize,
                    actual as usize
                );
            }
        }
    }

    /// Position near the caret and show without activating. Positioning
    /// cascade (classic :133-239): 1. TSF `GetTextExt` (primary —
    /// in-process, authoritative, passed in as `tsf_anchor`), 2. MSAA
    /// `AccessibleObjectFromWindow(OBJID_CARET)` (browsers), 3. raw
    /// `GetGUIThreadInfo` caret (classic Win32 apps), 4. near-mouse
    /// last-ditch. Just BELOW the caret line; flips ABOVE on bottom
    /// overflow (weasel rule — classic neither clamps nor flips); clamped
    /// into the NEAREST monitor's work area.
    pub(crate) fn show_at(&self, tsf_anchor: Option<(i32, i32, i32)>) {
        // SAFETY: GWLP_USERDATA holds the Box::into_raw WindowState set at window creation and leaked at WM_DESTROY (issue #104 — never freed); a non-null read always dereferences a valid allocation.
        unsafe {
            let p = GetWindowLongPtrW(self.hwnd, GWLP_USERDATA);
            if p == 0 {
                return;
            }
            let state = &*(p as *const WindowState);

            // Current placement (to skip redundant moves — a SetWindowPos per
            // keystroke at a jittering caret is the flicker source).
            let mut rc = RECT::default();
            let have_rc = GetWindowRect(self.hwnd, &mut rc).is_ok();
            let visible = IsWindowVisible(self.hwnd).as_bool();

            // Probe the caret: (x, line_top, line_bottom) in screen coords.
            // The MSAA/raw probes are LAZY — only when TSF has no anchor
            // (they are cross-process and slow; accLocation in particular).
            let anchor = tsf_anchor
                .or_else(|| msaa_caret().map(|(mx, mbottom, mh)| (mx, mbottom - mh, mbottom)))
                .or_else(|| raw_caret().map(|(rx, rbottom, rh)| (rx, rbottom - rh, rbottom)))
                .or_else(|| {
                    // Last resort before the generic fallback: near the mouse
                    // (classic Avro's near-mouse position mode) — never the
                    // window's top-left corner.
                    mouse_caret()
                });
            let Some((x, top, bottom)) = anchor else {
                // No anchor source at all: if we're already on screen, KEEP
                // the current position — never regress mid-word.
                if visible && have_rc {
                    return;
                }
                return self.show_fallback();
            };

            let rows = visible_row_count(state.items.len());
            let wnd_w = state.width;
            let wnd_h = state.caption_h + state.row_h * rows as i32;
            // The touch keyboard (if showing) shrinks the usable area — the
            // window repositions above it instead of under it.
            let tkb = (&*state.svc).tkb_rect();
            let work = shrink_for_tkb(work_area_near(x, top), tkb);
            let (px, py) = place_window(x, top, bottom, wnd_w, wnd_h, work);
            // Already visible at this position (±0): contents already
            // repainted by update(); skip the move — a reposition at the
            // same spot forces a full redraw.
            if visible && have_rc && rc.left == px && rc.top == py {
                return;
            }
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                px,
                py,
                0,
                0,
                SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            // SHOW only on the hidden->visible transition (moves report
            // IME_CHANGE via WM_MOVE above); `visible` was captured before
            // the SetWindowPos.
            if !visible {
                self.log_cloak();
                // Accessibility + light-dismiss (corvusskk pattern).
                NotifyWinEvent(
                    EVENT_OBJECT_IME_SHOW,
                    self.hwnd,
                    OBJID_CLIENT.0,
                    CHILDID_SELF as i32,
                );
                // UIA MenuOpened for screen readers.
                crate::uia::raise_menu(self.hwnd, true);
            }
        }
    }

    /// One `alog!` of `DWMWA_CLOAKED` at the hidden->visible transition:
    /// if our window ever shows in a shell host (UILess negotiation failed),
    /// is it cloaked where the shell hides desktop-band popups? 0 = visible,
    /// 1 = APP, 2 = SHELL, 4 = INHERITED.
    // SAFETY: DwmGetWindowAttribute on our own hwnd with a local out-u32 whose size is passed exactly.
    unsafe fn log_cloak(&self) {
        unsafe {
            let mut cloak = 0u32;
            let hr = DwmGetWindowAttribute(
                self.hwnd,
                DWMWA_CLOAKED,
                &mut cloak as *mut u32 as *mut core::ffi::c_void,
                std::mem::size_of::<u32>() as u32,
            );
            crate::alog!(
                "cand: first show cloak_hr={:?} cloak={cloak}",
                hr.map_err(|e| e.code().0)
            );
        }
    }

    /// First-show fallback when no caret source exists yet: near the
    /// foreground window's top-left, clamped on screen (better than a fixed
    /// (16,16) at the primary monitor's origin on multi-monitor systems).
    // SAFETY: ShowWindow/NotifyWinEvent on our own hwnd only; no foreign pointers.
    unsafe fn show_fallback(&self) {
        unsafe {
            let fg = GetForegroundWindow();
            let mut rc = RECT::default();
            if !fg.0.is_null() && GetWindowRect(fg, &mut rc).is_ok() {
                let x = rc.left + 16;
                let top = rc.top + 16;
                // Respect the touch keyboard like the main path.
                let tkb = {
                    let p = GetWindowLongPtrW(self.hwnd, GWLP_USERDATA);
                    if p == 0 {
                        None
                    } else {
                        (&*(*(p as *const WindowState)).svc).tkb_rect()
                    }
                };
                let work = shrink_for_tkb(work_area_near(x, top), tkb);
                let (px, py) = place_window(x, top, top + 24, 200, 100, work);
                let _ = SetWindowPos(
                    self.hwnd,
                    Some(HWND_TOPMOST),
                    px,
                    py,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
                // show_fallback only runs with no anchor (first show) -
                // SHOW unconditionally; moves report CHANGE via WM_MOVE.
                NotifyWinEvent(
                    EVENT_OBJECT_IME_SHOW,
                    self.hwnd,
                    OBJID_CLIENT.0,
                    CHILDID_SELF as i32,
                );
                // UIA MenuOpened for screen readers.
                crate::uia::raise_menu(self.hwnd, true);
            }
        }
    }

    /// New word started: the visible page restarts at the top (service
    /// calls this on the empty->composing transition).
    pub(crate) fn reset_view(&self) {
        // SAFETY: GWLP_USERDATA holds the Box::into_raw WindowState set at window creation and leaked at WM_DESTROY (issue #104 — never freed); a non-null read always dereferences a valid allocation.
        unsafe {
            let p = GetWindowLongPtrW(self.hwnd, GWLP_USERDATA);
            if p == 0 {
                return;
            }
            let state = &mut *(p as *mut WindowState);
            state.view_start = 0;
        }
    }

    /// Is the window currently shown? (FollowCaret='NO' keeps a visible
    /// window pinned at its position while its contents still refresh.)
    pub(crate) fn is_visible(&self) -> bool {
        // SAFETY: Win32 call with local in/out buffers and handles owned by this window/object; failures checked or explicitly ignored by design.
        unsafe { IsWindowVisible(self.hwnd).as_bool() }
    }

    pub(crate) fn hide(&self) {
        // SAFETY: Win32 call with local in/out buffers and handles owned by this window/object; failures checked or explicitly ignored by design.
        unsafe {
            if IsWindowVisible(self.hwnd).as_bool() {
                NotifyWinEvent(
                    EVENT_OBJECT_IME_HIDE,
                    self.hwnd,
                    OBJID_CLIENT.0,
                    CHILDID_SELF as i32,
                );
                // UIA MenuClosed for screen readers.
                crate::uia::raise_menu(self.hwnd, false);
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
    }

    pub(crate) fn destroy(self) {
        // SAFETY: Win32 call with local in/out buffers and handles owned by this window/object; failures checked or explicitly ignored by design.
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }

    /// The candidate window's HWND (the mode pill anchors next to it).
    pub(crate) fn hwnd(&self) -> HWND {
        self.hwnd
    }
}

// ---------------------------------------------------------------------------
// #133 Ruling C (option 1): the floating mode-toggle pill.
//
// A small 'অ ⇄ EN' button that is visible whenever the TIP is active on a
// Bangla profile (not only mid-composition), anchored next to the candidate
// strip while one is on screen. A click toggles via the DLL-internal toggle
// path the language-bar item uses — `TextService::toggle_openclose`, a
// compartment SetValue, NOT an edit session. The toggle is deferred out of
// the raw mouse-message frame with a posted message: edit sessions requested
// inside WM_LBUTTONDOWN re-enter the host and panic it (0xc0000409 incident,
// 506a11d); the only edit session on this path is the same finalize the
// OPENCLOSE sink already runs for every compartment flip.
// ---------------------------------------------------------------------------

const PILL_CLASS_NAME: &str = "AvroKeyboardModePillW";

/// Deferred-toggle message for the pill (app range per the WM_APP rule —
/// derived from the crate `WM_APP` constant, never `WM_USER`).
const WM_APP_PILL_TOGGLE: u32 = WM_APP + 1;

/// Deferred #24 re-probe: OnPopContext can fire before the pop completes,
/// so the editable-context probe is re-run after this message is dispatched
/// (the stack has settled by then). Same deferral shape as the toggle.
const WM_APP_PILL_PROBE: u32 = WM_APP + 3;

/// Deferred right-click menu (same wndproc-deferral rule as the toggle:
/// no work in the raw mouse frame).
const WM_APP_PILL_MENU: u32 = WM_APP + 5;

/// The pill's right-click menu commands: hide in the foreground app
/// (an opted-out app's pill is hidden, so there is nothing to right-click
/// to show it again there) and hide everywhere (the global switch).
const PILL_MENU_TOGGLE_APP: usize = 1;
const PILL_MENU_HIDE_GLOBAL: usize = 2;

/// The two input modes the pill can force before hiding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Bangla,
    English,
}

/// One command from the pill's right-click menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PillMenuCommand {
    /// Hide the pill everywhere (`TouchModePill` off).
    HideGlobal,
    /// Hide it only in the app that was right-clicked.
    HideForApp,
}

/// The hidden-list write a command performs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PillHiddenWrite {
    Global,
    App,
}

/// What a menu command does, decided without a window (unit-tested).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PillMenuAction {
    /// Mode to force before hiding (`None` = already Bangla, nothing to do).
    pub(crate) language_change: Option<Mode>,
    pub(crate) write_hidden: PillHiddenWrite,
}

/// Pure menu decision (#165): hiding the pill takes away the touch way back
/// to Bangla, so a hide while English forces Bangla first; both commands
/// hide, globally or per app.
fn decide_pill_menu(cmd: PillMenuCommand, current: Mode) -> PillMenuAction {
    PillMenuAction {
        language_change: (current == Mode::English).then_some(Mode::Bangla),
        write_hidden: match cmd {
            PillMenuCommand::HideGlobal => PillHiddenWrite::Global,
            PillMenuCommand::HideForApp => PillHiddenWrite::App,
        },
    }
}

/// Closed (Latin) pill background — slate, matching the lang-bar closed
/// icon (`lang_bar::make_icon`). Open uses the theme selection accent.
const PILL_BG_CLOSED: COLORREF = COLORREF(0x00606060);

/// The pill label — the ruling's 'অ ⇄ EN'. The Bangla glyph comes from the
/// parser atom (the no-char-literal-when-a-constant-exists rule, audit #118
/// F-10); '⇄' font-links where Nirmala UI lacks it.
fn pill_label() -> String {
    format!("{} ⇄ EN", avro_keyboard_parser::bangla::B_A)
}

/// Pure placement decision (unit-tested): the pill sits to the RIGHT of the
/// candidate strip, top-aligned; flips LEFT of the strip when the right
/// side overflows the (TKB-shrunk) work area; clamped on both axes.
fn place_pill(cand: RECT, pill_w: i32, pill_h: i32, work: RECT) -> (i32, i32) {
    let mut x = cand.right;
    if x + pill_w > work.right {
        x = cand.left - pill_w; // flip left of the strip
    }
    let x = x.clamp(work.left, (work.right - pill_w).max(work.left));
    let y = cand
        .top
        .clamp(work.top, (work.bottom - pill_h).max(work.top));
    (x, y)
}

/// Pure placement for the IDLE pill (no strip to anchor to): the caret line
/// box when TSF gave one (#164), else the foreground window's bottom-right
/// corner (16px inset). A caret anchors just below the line (flipping above
/// on bottom overflow, the candidate strip's rule); the persisted drag
/// offset then shifts the result and everything clamps into the
/// (TKB-shrunk) work area.
/// Composed idle-placement seam pinned by the tests; the show path computes
/// the base once (it keeps it for drags) and applies the offset itself.
#[cfg(test)]
fn pill_idle_position(
    caret: Option<(i32, i32, i32)>,
    fg: RECT,
    pill_w: i32,
    pill_h: i32,
    offset: POINT,
    work: RECT,
) -> (i32, i32) {
    apply_pill_offset(
        pill_idle_base(caret, fg, pill_w, pill_h, work),
        offset,
        pill_w,
        pill_h,
        work,
    )
}

/// The offset-free idle placement (see [`pill_idle_position`]): also what a
/// drag offsets from.
fn pill_idle_base(
    caret: Option<(i32, i32, i32)>,
    fg: RECT,
    pill_w: i32,
    pill_h: i32,
    work: RECT,
) -> (i32, i32) {
    match caret {
        Some((x, top, bottom)) => {
            let mut y = bottom;
            if y + pill_h > work.bottom {
                y = top - pill_h; // flip above the line
            }
            (x, y)
        }
        None => (
            (fg.right - pill_w - 16).max(fg.left),
            (fg.bottom - pill_h - 16).max(fg.top),
        ),
    }
}

/// Pure: shift a pill placement by the persisted drag offset and clamp into
/// the work area - an offset can never push the pill off screen.
fn apply_pill_offset(
    pos: (i32, i32),
    offset: POINT,
    pill_w: i32,
    pill_h: i32,
    work: RECT,
) -> (i32, i32) {
    let x = (pos.0 + offset.x).clamp(work.left, (work.right - pill_w).max(work.left));
    let y = (pos.1 + offset.y).clamp(work.top, (work.bottom - pill_h).max(work.top));
    (x, y)
}

/// Pure drag result (unit-tested): the offset to persist after a drag, given
/// the pill's offset-free base position. The raw offset is clamped so
/// `base + offset` keeps the whole pill inside the work area.
fn clamp_drag_offset(
    offset: (i32, i32),
    base: (i32, i32),
    pill_w: i32,
    pill_h: i32,
    work: RECT,
) -> (i32, i32) {
    let min_x = work.left - base.0;
    let max_x = (work.right - pill_w - base.0).max(min_x);
    let min_y = work.top - base.1;
    let max_y = (work.bottom - pill_h - base.1).max(min_y);
    (offset.0.clamp(min_x, max_x), offset.1.clamp(min_y, max_y))
}

/// Pure visibility decision (unit-tested — the S1 seam): the pill shows
/// only while the thread it is anchored to owns the foreground AND the
/// focused TSF context is a real text-input context (#24). Mirrors the
/// badge's foreground matching (host `badge_truth`, §badge-announce): the
/// exact thread-id leg serves classic apps (TIP thread = the window
/// thread); the process-id leg serves TSF-aware hosts that activate the TIP
/// on a worker thread whose foreground window sits on another thread of the
/// same process. An unreadable foreground (0, 0) never shows.
///
/// `has_editable_context` is the text-input leg: TSF activates a TIP on ANY
/// hwnd focus (image viewers included), so foreground ownership alone put
/// the pill over non-text windows at arbitrary coordinates. The caller
/// supplies it from the focused ITfContext (`edit_session::context_is_editable`
/// — an editable-range read under a real edit cookie). Two pills can still
/// coincide inside one process (thread-per-window apps) — the same coarse
/// answer the badge gives, accepted there.
pub(crate) fn pill_visible(
    self_tid: u32,
    self_pid: u32,
    fg_tid: u32,
    fg_pid: u32,
    has_editable_context: bool,
) -> bool {
    has_editable_context && fg_tid != 0 && (self_tid == fg_tid || self_pid == fg_pid)
}

/// The foreground window's (thread, process) pair — (0, 0) when unreadable.
/// The same reading the host's badge foreground matching consumes.
// SAFETY: read-only foreground query with a local out-pid.
pub(crate) fn foreground_owner() -> (u32, u32) {
    // SAFETY: Win32 call with local in/out buffers; failure yields (0, 0).
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return (0, 0);
        }
        let mut pid = 0u32;
        let tid = GetWindowThreadProcessId(fg, Some(&mut pid));
        (tid, pid)
    }
}

/// The foreground executable's (lowercased match key, raw file name) pair,
/// captured when the pill menu is invoked: the foreground can change while
/// the posted menu message waits in the queue, so the handler must target
/// the app that was actually right-clicked, and the label shows its real
/// casing (matching stays case-insensitive on the key).
fn foreground_exe_identity() -> Option<(String, String)> {
    let (_, pid) = foreground_owner();
    let path = exe_path_for_pid(pid)?;
    Some((exe_file_name(&path), exe_display_name(&path)))
}

/// File name of one process's executable, lowercased. `pid` is the
/// foreground owner the caller already read (0 = unreadable).
fn exe_name_for_pid(pid: u32) -> Option<String> {
    exe_path_for_pid(pid).map(|path| exe_file_name(&path))
}

/// Full executable path for a foreground pid, falling back to our own
/// module: the pill only shows while the foreground belongs to THIS process
/// (pill_visible's tid/pid legs), so our module is the same app when the
/// foreground query is refused (protected processes). UWP frames report
/// ApplicationFrameHost.exe, not the hosted app (accepted caveat).
fn exe_path_for_pid(pid: u32) -> Option<String> {
    if pid != 0 {
        if let Some(path) = process_exe_path(pid) {
            return Some(path);
        }
    }
    own_exe_path()
}

/// Full executable path of one process. `None` when the process cannot be
/// opened or queried.
fn process_exe_path(pid: u32) -> Option<String> {
    // SAFETY: read-only process query; the handle is closed on every path and the path buffer is a local out-buffer.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        if !ok || len == 0 {
            return None;
        }
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }
}

/// This DLL host process's full executable path.
fn own_exe_path() -> Option<String> {
    // SAFETY: local path buffer; the API writes at most the buffer length passed.
    unsafe {
        let mut buf = [0u16; 512];
        let len = GetModuleFileNameW(None, &mut buf) as usize;
        (len > 0).then(|| String::from_utf16_lossy(&buf[..len]))
    }
}

/// Last path component, ASCII-lowercased ("C:\\X\\Notepad.EXE" ->
/// "notepad.exe"). ASCII is the executable-name domain and matches the
/// persisted form (`settings::pill_hidden_apps_from_raw`), so the match key
/// and the stored list fold the same way.
fn exe_file_name(path: &str) -> String {
    exe_display_name(path).to_ascii_lowercase()
}

/// Last path component with its original casing ("C:\\X\\Notepad.EXE" ->
/// "Notepad.EXE") — what the pill menu's label shows.
fn exe_display_name(path: &str) -> String {
    path.rsplit(['\\', '/'])
        .next()
        .unwrap_or_default()
        .to_string()
}

/// Per-app opt-out decision (unit-tested): the pill is hidden when the
/// foreground executable is in the persisted list. Case-insensitive; an
/// unreadable exe (empty) never matches, so it never hides the pill.
pub(crate) fn pill_hidden_for_app(hidden_apps: &[String], exe: &str) -> bool {
    !exe.is_empty() && hidden_apps.iter().any(|a| a.eq_ignore_ascii_case(exe))
}

/// Per-app opt-out for the pill, read live: true when the executable of the
/// foreground process is in the persisted hidden list. The hive is read on
/// every evaluation so a right-click menu flip or a settings-app edit
/// applies without a restart. Evaluations happen on foreground/focus events
/// AND on the anchor path (every composition update, i.e. per keystroke
/// while composing) - that is one HKCU open + REG_SZ read per keystroke,
/// accepted as negligible next to the TSF composition work itself, in
/// exchange for no cache to invalidate (a pid-keyed cache would miss a
/// settings edit while the same app stays foreground).
///
/// `fg_pid` is the foreground owner the caller already read for
/// `pill_visible`: taking it (instead of querying the foreground again)
/// keeps the veto attributed to the same app that passed the visibility rule.
pub(crate) fn pill_hidden_for_foreground_pid(fg_pid: u32) -> bool {
    let apps = crate::settings::load_touch_pill_hidden_apps();
    if apps.is_empty() {
        return false;
    }
    exe_name_for_pid(fg_pid).is_some_and(|exe| pill_hidden_for_app(&apps, &exe))
}

/// ONE visibility decision for the pill (unit-tested seam): the
/// foreground/editable rule AND the per-app opt-out veto. Every show path
/// must consult this - the sync path and the composition-time anchor alike
/// - or a hidden app's pill comes back on the next keystroke.
pub(crate) fn pill_show_decision(
    self_tid: u32,
    self_pid: u32,
    fg_tid: u32,
    fg_pid: u32,
    has_editable_context: bool,
    hidden_for_app: bool,
) -> bool {
    pill_visible(self_tid, self_pid, fg_tid, fg_pid, has_editable_context) && !hidden_for_app
}

struct PillState {
    svc: *const crate::service::TextService_Impl,
    font: HFONT,
    /// DPI the font/size were built for (WM_DPICHANGED rebuilds them).
    dpi: u32,
    width: i32,
    height: i32,
    /// OPENCLOSE state the pill reflects (accent open, slate closed).
    open: bool,
    label_utf16: Vec<u16>,
    palette: crate::theme::Palette,
    /// The EVENT_SYSTEM_FOREGROUND hook (S1) — unhooked at WM_DESTROY.
    fg_hook: HWINEVENTHOOK,
    /// Drag bookkeeping: (cursor, window origin) captured at WM_LBUTTONDOWN,
    /// None between drags (cleared on release/capture loss).
    drag_origin: Cell<Option<(POINT, POINT)>>,
    /// The pointer moved past the click threshold: the release persists the
    /// offset instead of toggling the mode.
    dragging: Cell<bool>,
    /// Offset-free placement of the last show: a drag persists
    /// `dropped - last_base` (clamped), so the nudge is relative to wherever
    /// the pill was anchored, not an absolute screen position.
    last_base: Cell<Option<POINT>>,
}

thread_local! {
    /// The pill's service pointer on THIS TIP thread (set at pill creation,
    /// cleared at destruction). The foreground WinEvent hook delivers on the
    /// registering thread's pump, so the callback reads its own thread's
    /// slot only — no cross-thread sharing (one pill per thread, like the
    /// candidate window).
    static PILL_SVC: RefCell<*const crate::service::TextService_Impl> =
        const { RefCell::new(std::ptr::null()) };
    /// The app captured at WM_RBUTTONUP for the deferred menu:
    /// (lowercased match key, raw file name for the label). The foreground
    /// can change while the posted message waits, so the handler must not
    /// re-query and attribute the choice to a different app.
    static PILL_MENU_TARGET: RefCell<Option<(String, String)>> = const { RefCell::new(None) };
    /// True while the pill's modal menu loop is running (see
    /// `MenuOpenGuard`); the visibility sync defers while it is set.
    static PILL_MENU_OPEN: Cell<bool> = const { Cell::new(false) };
}

/// True while the pill's modal right-click menu is up. The visibility sync
/// defers while it is: hiding the owner would dismiss the menu the user is
/// interacting with (TrackPopupMenu's loop dispatches queued probes and
/// foreground WinEvents to this same thread).
pub(crate) fn pill_menu_open() -> bool {
    PILL_MENU_OPEN.with(Cell::get)
}

/// RAII re-entrancy guard for the pill's right-click menu.
/// `TrackPopupMenu` runs a modal message loop that dispatches queued
/// messages back into the same wndproc: a second `WM_APP_PILL_MENU` (fast
/// double right-click) would nest a second menu. Dropped when the loop
/// returns, on every path.
struct MenuOpenGuard;

impl MenuOpenGuard {
    /// `None` when a menu is already open on this thread.
    fn enter() -> Option<Self> {
        PILL_MENU_OPEN.with(|open| {
            if open.replace(true) {
                None
            } else {
                Some(MenuOpenGuard)
            }
        })
    }
}

impl Drop for MenuOpenGuard {
    fn drop(&mut self) {
        PILL_MENU_OPEN.with(|open| open.set(false));
    }
}

// SAFETY: EVENT_SYSTEM_FOREGROUND callback (WINEVENT_OUTOFCONTEXT) is delivered on the registering TIP thread's pump; the TLS slot it reads belongs to that same thread and holds the service pointer only while the hook is alive (unhooked at WM_DESTROY before the slot clears). Never unwraps (COM-callback panic rule).
extern "system" fn pill_fg_winevent_proc(
    _hook: HWINEVENTHOOK,
    _event: u32,
    _hwnd: HWND,
    _idobject: i32,
    _idchild: i32,
    _ideventthread: u32,
    _dwmseventtime: u32,
) {
    PILL_SVC.with(|cell| {
        let p = *cell.borrow();
        if p.is_null() {
            return;
        }
        // SAFETY: the slot holds the service pointer set at this thread's pill creation; the service destroys the pill (unhooking first) before its own release, so the pointer outlives the hook.
        let svc = unsafe { &*p };
        svc.sync_mode_pill_visibility();
    });
}

static PILL_CLASS_ONCE: Once = Once::new();

fn pill_class_name() -> &'static [u16] {
    static NAME: OnceLock<Vec<u16>> = OnceLock::new();
    NAME.get_or_init(|| load_unique_name(PILL_CLASS_NAME))
}

// SAFETY: one-time WNDCLASSEXW registration; class_name (a static Vec) outlives RegisterClassExW.
unsafe fn register_pill_class() {
    PILL_CLASS_ONCE.call_once(|| unsafe {
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_SAVEBITS,
            lpfnWndProc: Some(pill_wnd_proc),
            hInstance: crate::com::module_handle().into(),
            lpszClassName: PCWSTR(pill_class_name().as_ptr()),
            hbrBackground: Default::default(),
            ..Default::default()
        };
        if RegisterClassExW(&wc) == 0 {
            crate::alog!(
                "mode pill: RegisterClassExW failed err={}",
                std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
            );
        }
    });
}

// SAFETY: OS wndproc for our registered pill class — GWLP_USERDATA (the PillState box) is set at creation and freed at WM_DESTROY (single-threaded: no cross-thread readers, unlike the candidate window's leaked box); every arm touches only our own window/objects and never unwraps (COM-callback panic rule).
extern "system" fn pill_wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => unsafe { paint_pill(hwnd) },
        // Clicks belong to the pill (never pass through to the document).
        WM_NCHITTEST => LRESULT(HTCLIENT as isize),
        // Never activate (WS_EX_NOACTIVATE covers the common paths).
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        // UIA discovery (#133 L4): screen readers see IME_Mode_Pill.
        WM_GETOBJECT => crate::uia::return_pill_provider(hwnd, wparam, lparam),
        WM_LBUTTONDOWN => unsafe {
            // Begin a possible drag: capture the mouse so moves and the
            // release come to us even outside the pill. The click-vs-drag
            // decision is made at release; a plain click still toggles,
            // deferred out of the raw mouse frame (module comment).
            let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
            if p != 0 {
                let state = &*(p as *const PillState);
                let mut cursor = POINT::default();
                let mut rc = RECT::default();
                if GetCursorPos(&mut cursor).is_ok() && GetWindowRect(hwnd, &mut rc).is_ok() {
                    state.drag_origin.set(Some((
                        cursor,
                        POINT {
                            x: rc.left,
                            y: rc.top,
                        },
                    )));
                    state.dragging.set(false);
                    SetCapture(hwnd);
                }
            }
            LRESULT(0)
        },
        WM_MOUSEMOVE => unsafe {
            pill_drag_move(hwnd);
            LRESULT(0)
        },
        WM_LBUTTONUP => unsafe {
            pill_drag_end(hwnd);
            LRESULT(0)
        },
        // Capture lost (another window took it, or the release above):
        // drop the drag bookkeeping so a later move cannot move the pill.
        WM_CAPTURECHANGED => unsafe {
            let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
            if p != 0 {
                let state = &*(p as *const PillState);
                state.drag_origin.set(None);
                state.dragging.set(false);
            }
            LRESULT(0)
        },
        WM_RBUTTONUP => unsafe {
            // Capture the clicked app NOW: the menu handler runs when the
            // posted message is dispatched, and the foreground may have
            // changed by then (it must never target a different app).
            PILL_MENU_TARGET.with(|target| *target.borrow_mut() = foreground_exe_identity());
            // Same deferral for the per-app opt-out menu.
            // SAFETY: Win32 message post to our own window; result ignored by design (a lost post loses one click).
            let _ = PostMessageW(Some(hwnd), WM_APP_PILL_MENU, WPARAM(0), LPARAM(0));
            LRESULT(0)
        },
        WM_APP_PILL_MENU => unsafe { show_pill_app_menu(hwnd) },
        WM_APP_PILL_TOGGLE => unsafe {
            let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
            if p != 0 {
                // SAFETY: GWLP_USERDATA holds the PillState box set at window creation; the service owns the pill and destroys it at Deactivate before release, so the pointer is valid for the window's lifetime.
                let state = &*(p as *const PillState);
                let svc = &*state.svc;
                svc.toggle_openclose();
                crate::alog!("pill: click toggled compartment");
            }
            LRESULT(0)
        },
        // #24: the deferred editable-context re-probe (posted from
        // OnPopContext, where the pop may not have completed yet). Same
        // GWLP_USERDATA contract as the toggle arm above.
        WM_APP_PILL_PROBE => unsafe {
            let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
            if p != 0 {
                // SAFETY: GWLP_USERDATA holds the PillState box set at window creation; the service owns the pill and destroys it at Deactivate before release, so the pointer is valid for the window's lifetime.
                let state = &*(p as *const PillState);
                let svc = &*state.svc;
                svc.update_pill_editable_context();
                svc.sync_mode_pill_visibility();
            }
            LRESULT(0)
        },
        // The window moved to a different-DPI monitor: rebuild font + size,
        // take the system-suggested rect.
        WM_DPICHANGED => unsafe { on_pill_dpi_changed(hwnd, wparam, lparam) },
        // Live theme: dark/light flip, accent change or WM_THEMECHANGED
        // (high-contrast toggle) -> re-resolve the palette + repaint.
        WM_SETTINGCHANGE | WM_DWMCOLORIZATIONCOLORCHANGED | WM_THEMECHANGED => unsafe {
            retheme_pill(hwnd);
            DefWindowProcW(hwnd, msg, wparam, lparam)
        },
        WM_DESTROY => unsafe {
            let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
            if p != 0 {
                let state = &mut *(p as *mut PillState);
                if !state.fg_hook.is_invalid() {
                    // SAFETY: unhooks the hook registered at creation (same handle); after this the foreground callback can no longer run.
                    let _ = UnhookWinEvent(state.fg_hook);
                }
                let _ = DeleteObject(state.font.into());
                // Single-threaded with no cross-thread readers (the
                // candidate window's box must stay leaked for its UIA
                // providers; this one is freed instead of leaking one box
                // per activation).
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Box::from_raw(state as *mut PillState));
            }
            LRESULT(0)
        },
        // SAFETY: Win32 call with local in/out buffers and handles owned by this window/object; failures checked or explicitly ignored by design.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

// SAFETY: same hwnd/GWLP_USERDATA contract as pill_wnd_proc; drag bookkeeping lives in Cells, so no borrow spans a Win32 call.
unsafe fn pill_drag_move(hwnd: HWND) {
    unsafe {
        if GetCapture() != hwnd {
            return;
        }
        let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
        if p == 0 {
            return;
        }
        let state = &*(p as *const PillState);
        let Some((origin_cursor, origin_window)) = state.drag_origin.get() else {
            return;
        };
        let mut cursor = POINT::default();
        if GetCursorPos(&mut cursor).is_err() {
            return;
        }
        let dx = cursor.x - origin_cursor.x;
        let dy = cursor.y - origin_cursor.y;
        if !state.dragging.get() {
            // A few pixels of slop keep a shaky click a click.
            let threshold = scaled(state.dpi, 3);
            if dx.abs() < threshold && dy.abs() < threshold {
                return;
            }
            state.dragging.set(true);
        }
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            origin_window.x + dx,
            origin_window.y + dy,
            0,
            0,
            SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

// SAFETY: same hwnd/GWLP_USERDATA contract as pill_wnd_proc; the drag state is read into locals before any call that can re-enter.
unsafe fn pill_drag_end(hwnd: HWND) {
    unsafe {
        let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
        if p == 0 {
            let _ = ReleaseCapture();
            return;
        }
        let state = &*(p as *const PillState);
        let origin = state.drag_origin.take();
        let dragged = state.dragging.replace(false);
        let _ = ReleaseCapture();
        if !dragged {
            // A click, not a drag: the toggle stays deferred out of the raw
            // mouse frame (see the module comment).
            let _ = PostMessageW(Some(hwnd), WM_APP_PILL_TOGGLE, WPARAM(0), LPARAM(0));
            return;
        }
        let Some((_, origin_window)) = origin else {
            return;
        };
        let mut dropped = RECT::default();
        if GetWindowRect(hwnd, &mut dropped).is_err() {
            return;
        }
        // The pill sat at base+old offset when the drag began; last_base is
        // the offset-free placement of the last show, so the persisted nudge
        // stays relative to the anchor (caret/strip), not to the screen.
        let base = state
            .last_base
            .get()
            .map(|b| (b.x, b.y))
            .unwrap_or((origin_window.x, origin_window.y));
        let tkb = (&*state.svc).tkb_rect();
        let work = shrink_for_tkb(work_area_near(dropped.left, dropped.top), tkb);
        let raw = (dropped.left - base.0, dropped.top - base.1);
        let (dx, dy) = clamp_drag_offset(raw, base, state.width, state.height, work);
        if crate::settings::save_touch_pill_offset(dx, dy) {
            crate::alog!("pill: drag offset saved dx={dx} dy={dy}");
        }
    }
}

// SAFETY: same hwnd/GWLP_USERDATA contract as pill_wnd_proc; shows the per-app opt-out menu and applies the choice. Holds MenuOpenGuard for the modal loop, so a re-entrant dispatch is a no-op.
unsafe fn show_pill_app_menu(hwnd: HWND) -> LRESULT {
    // SAFETY: GWLP_USERDATA holds the PillState box set at window creation; a non-null read always dereferences a valid allocation.
    unsafe {
        // One menu per pill: TrackPopupMenu's modal loop re-enters this
        // wndproc (queued second right-click, probe, foreground WinEvent).
        let Some(guard) = MenuOpenGuard::enter() else {
            return LRESULT(0);
        };
        // Consume the captured app BEFORE the window-state check: an early
        // return must not leave a stale target behind (the next right-click
        // would overwrite it anyway - this just makes the invariant explicit).
        let Some((exe, display)) = PILL_MENU_TARGET.with(|target| target.borrow_mut().take())
        else {
            return LRESULT(0); // no app to attribute the choice to
        };
        let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
        if p == 0 {
            return LRESULT(0);
        }
        // NOTE: no PillState reference is held across the modal loop below -
        // re-entrant dispatches can free the box; the tail re-reads it.
        // Captured at WM_RBUTTONUP (see there): never re-query here, or a
        // foreground change between click and dispatch would target a
        // different app than the one the user right-clicked.
        // An app in the hidden list has its pill hidden, so it cannot be
        // right-clicked: this menu only ever offers to hide.
        let app_label = format!("Hide in {display}");
        let global_label = "Hide pill";
        let Ok(menu) = CreatePopupMenu() else {
            return LRESULT(0); // no menu this click; the next right-click retries
        };
        let app_label: Vec<u16> = app_label.encode_utf16().chain(std::iter::once(0)).collect();
        let global_label: Vec<u16> = global_label
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let appended = AppendMenuW(
            menu,
            MENU_ITEM_FLAGS(0),
            PILL_MENU_TOGGLE_APP,
            PCWSTR(app_label.as_ptr()),
        )
        .is_ok()
            && AppendMenuW(
                menu,
                MENU_ITEM_FLAGS(0),
                PILL_MENU_HIDE_GLOBAL,
                PCWSTR(global_label.as_ptr()),
            )
            .is_ok();
        if !appended {
            // A half-built popup would show fewer commands than it means:
            // drop it instead.
            let _ = DestroyMenu(menu);
            return LRESULT(0);
        }
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        // Classic dismissal recipe (host tray menu): foreground the owner
        // before TrackPopupMenu, post WM_NULL after, or the menu never
        // closes on an outside click.
        let _ = SetForegroundWindow(hwnd);
        let chosen = TrackPopupMenu(
            menu,
            TRACK_POPUP_MENU_FLAGS(TPM_RETURNCMD.0 | TPM_RIGHTBUTTON.0 | TPM_NONOTIFY.0),
            pt.x,
            pt.y,
            Some(0),
            hwnd,
            None,
        );
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        // The modal loop is over: release the guard so the sync below (and
        // any probe it deferred) can run again.
        drop(guard);
        // TrackPopupMenu dispatches re-entrant work (a Deactivate can destroy
        // the pill and free its box), so the pre-loop read is dead here:
        // re-read the window's user data and null-check before using it.
        let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
        if p == 0 {
            return LRESULT(0);
        }
        let state = &*(p as *const PillState);
        let svc = &*state.svc;
        let cmd = match chosen.0 as usize {
            PILL_MENU_TOGGLE_APP => Some(PillMenuCommand::HideForApp),
            PILL_MENU_HIDE_GLOBAL => Some(PillMenuCommand::HideGlobal),
            _ => None,
        };
        if let Some(cmd) = cmd {
            let current = if svc.is_compartment_open() {
                Mode::Bangla
            } else {
                Mode::English
            };
            svc.apply_pill_menu_action(decide_pill_menu(cmd, current), &exe);
        } else {
            // Re-sync on a plain dismissal too: the menu deferred
            // foreground/probe events while it was open.
            svc.sync_mode_pill_visibility();
        }
        LRESULT(0)
    }
}

// SAFETY: same hwnd/GWLP_USERDATA contract as pill_wnd_proc; draws the rounded label.
unsafe fn paint_pill(hwnd: HWND) -> LRESULT {
    // SAFETY: GWLP_USERDATA holds the PillState box set at window creation; a non-null read always dereferences a valid allocation.
    unsafe {
        let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
        if p == 0 {
            return LRESULT(0);
        }
        let state = &*(p as *const PillState);
        let mut ps = PAINTSTRUCT::default();
        // SAFETY: Win32 call with local in/out buffers and handles owned by this window/object; failures checked or explicitly ignored by design.
        let hdc = BeginPaint(hwnd, &mut ps);
        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        // Accent pill (open/Bangla) vs slate (closed/Latin) — the color
        // story of the lang-bar icon and tray badge; GDI+ rounded fill
        // with a flat-fill fallback (same shape as the candidate rows).
        let bg = if state.open {
            state.palette.selection
        } else {
            PILL_BG_CLOSED
        };
        let inset = scaled(state.dpi, 2);
        let radius = (scaled(state.dpi, 8) - inset).max(2);
        let mut inner = rc;
        inner.left += inset;
        inner.top += inset;
        inner.right -= inset;
        inner.bottom -= inset;
        if !fill_rounded_selection(hdc, inner, bg, radius) {
            let brush = CreateSolidBrush(bg);
            FillRect(hdc, &inner, brush);
            let _ = DeleteObject(brush.into());
        }
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(
            hdc,
            if state.open {
                state.palette.selection_text
            } else {
                COLORREF(0x00FF_FFFF)
            },
        );
        let old_font = SelectObject(hdc, state.font.into());
        let mut buf = state.label_utf16.clone();
        DrawTextW(
            hdc,
            &mut buf,
            &mut rc,
            DT_CENTER | DT_SINGLELINE | DT_VCENTER,
        );
        let _ = SelectObject(hdc, old_font);
        let _ = EndPaint(hwnd, &ps);
        LRESULT(0)
    }
}

// SAFETY: WM_DPICHANGED handler for the pill: rebuild font + measured size and take the system-suggested rect; same hwnd/GWLP_USERDATA contract.
unsafe fn on_pill_dpi_changed(hwnd: HWND, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
        if p == 0 {
            return LRESULT(0);
        }
        let state = &mut *(p as *mut PillState);
        let new_dpi = (wparam.0 as u32 >> 16) & 0xFFFF;
        if new_dpi == 0 || new_dpi == state.dpi {
            return LRESULT(0);
        }
        let _ = DeleteObject(state.font.into());
        state.dpi = new_dpi;
        state.font = make_font(new_dpi, 11);
        let (w, h) = measure_pill(hwnd, state.font, new_dpi, &state.label_utf16);
        state.width = w;
        state.height = h;
        let suggested = lparam.0 as *const RECT;
        if !suggested.is_null() {
            let rc = &*suggested;
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                rc.left,
                rc.top,
                state.width,
                state.height,
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
        }
        let _ = InvalidateRect(Some(hwnd), None, true);
        LRESULT(0)
    }
}

// SAFETY: same hwnd/GWLP_USERDATA contract as pill_wnd_proc; re-resolves the palette through the live state pointer on the UI thread.
unsafe fn retheme_pill(hwnd: HWND) {
    unsafe {
        let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
        if p == 0 {
            return;
        }
        let state = &mut *(p as *mut PillState);
        state.palette = crate::theme::Palette::system();
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

/// Pill size from the measured label + DPI-scaled padding; falls back to a
/// fixed box when measurement or the DC fails (never smaller than the
/// fallback, so the label never clips under a weird font).
// SAFETY: GDI measure on the caller's window with local buffers; the DC is released on every path.
unsafe fn measure_pill(hwnd: HWND, font: HFONT, dpi: u32, label: &[u16]) -> (i32, i32) {
    // SAFETY: Win32 call with local in/out buffers and handles owned by this window/object; failures checked or explicitly ignored by design.
    unsafe {
        let mut w = scaled(dpi, 68);
        let mut h = scaled(dpi, 22);
        let hdc = GetDC(Some(hwnd));
        if hdc.is_invalid() {
            return (w, h);
        }
        let old = SelectObject(hdc, font.into());
        let mut size = SIZE::default();
        if GetTextExtentPoint32W(hdc, label, &mut size).as_bool() && size.cx > 0 {
            w = w.max(size.cx + scaled(dpi, 16));
            h = h.max(size.cy + scaled(dpi, 6));
        }
        let _ = SelectObject(hdc, old);
        ReleaseDC(Some(hwnd), hdc);
        (w, h)
    }
}

/// The floating mode pill (Copy: one HWND — service-side bookkeeping is a
/// `RefCell<Option<ModePill>>`, so borrows end before Win32 calls).
#[derive(Clone, Copy)]
pub(crate) struct ModePill {
    hwnd: HWND,
}

impl ModePill {
    /// Create the (hidden) pill. Called on each `Activate` on the host UI
    /// thread; destroyed on `Deactivate` (or a settings flip).
    pub(crate) fn create(
        svc: *const crate::service::TextService_Impl,
        owner: HWND,
    ) -> Option<Self> {
        // SAFETY: window creation on the current thread with the class registered above; creation parameters are locals.
        unsafe {
            register_pill_class();
            let hwnd = create_popup("mode pill", pill_class_name(), 10, 10, owner)?;
            let dpi = GetDpiForWindow(hwnd);
            let font = make_font(dpi, 11);
            let label = pill_label();
            let label_utf16: Vec<u16> = label.encode_utf16().collect();
            let (width, height) = measure_pill(hwnd, font, dpi, &label_utf16);
            let state = Box::new(PillState {
                svc,
                font,
                dpi,
                width,
                height,
                open: true,
                label_utf16,
                palette: crate::theme::Palette::system(),
                fg_hook: HWINEVENTHOOK::default(),
                drag_origin: Cell::new(None),
                dragging: Cell::new(false),
                last_base: Cell::new(None),
            });
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(state) as isize);
            // DWM probes (call-and-probe): rounded corners + no border on
            // Windows 11; E_INVALIDARG keeps the Win10 square look.
            let round = DWMWCP_ROUND;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                &round as *const _ as *const core::ffi::c_void,
                std::mem::size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
            );
            let no_border: u32 = 0xFFFF_FFFE; // DWMWA_COLOR_NONE
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_BORDER_COLOR,
                &no_border as *const u32 as *const core::ffi::c_void,
                std::mem::size_of::<u32>() as u32,
            );
            // S1: foreground changes drive this pill's visibility. The hook
            // is OUTOFCONTEXT — events deliver on THIS thread's pump (the
            // same one that runs the pill window), and the callback reads
            // the thread-local service slot (create's outer unsafe covers
            // the registration call).
            let fg_hook = SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                None,
                Some(pill_fg_winevent_proc),
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            );
            {
                let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut PillState;
                if !p.is_null() {
                    (*p).fg_hook = fg_hook;
                }
            }
            PILL_SVC.with(|cell| *cell.borrow_mut() = svc);
            Some(Self { hwnd })
        }
    }

    /// Reflect the OPENCLOSE state: accent (open/Bangla) vs slate
    /// (closed/Latin) — the color story of the lang-bar icon and tray
    /// badge. Repaints only on a real flip.
    pub(crate) fn set_open(&self, open: bool) {
        // SAFETY: GWLP_USERDATA holds the PillState box set at window creation and freed at WM_DESTROY; a non-null read always dereferences a valid allocation; UI-thread only.
        unsafe {
            let p = GetWindowLongPtrW(self.hwnd, GWLP_USERDATA);
            if p == 0 {
                return;
            }
            let state = &mut *(p as *mut PillState);
            if state.open != open {
                state.open = open;
                let _ = InvalidateRect(Some(self.hwnd), None, true);
            }
        }
    }

    /// #24: post the deferred editable-context re-probe to this pill's
    /// message loop (OnPopContext can fire before the pop completes; the
    /// message is dispatched after the stack settles). A failed post only
    /// loses one refresh - the next focus transition re-probes.
    pub(crate) fn post_probe(&self) -> bool {
        // SAFETY: Win32 message post to our own window; failure reported to the caller.
        unsafe { PostMessageW(Some(self.hwnd), WM_APP_PILL_PROBE, WPARAM(0), LPARAM(0)).is_ok() }
    }

    /// Anchor next to the candidate strip (right side, top-aligned; flips
    /// left on overflow; respects the touch-keyboard work area). A no-op
    /// when already visible at that exact position — the strip skips
    /// redundant moves the same way (flicker rule).
    pub(crate) fn anchor_next_to(&self, cand: HWND) {
        // SAFETY: GWLP_USERDATA holds the PillState box set at window creation and freed at WM_DESTROY; a non-null read always dereferences a valid allocation; UI-thread only.
        unsafe {
            let p = GetWindowLongPtrW(self.hwnd, GWLP_USERDATA);
            if p == 0 {
                return;
            }
            let state = &*(p as *const PillState);
            let mut rc = RECT::default();
            if GetWindowRect(cand, &mut rc).is_err() {
                return;
            }
            let tkb = (&*state.svc).tkb_rect();
            let work = shrink_for_tkb(work_area_near(rc.right, rc.top), tkb);
            let base = place_pill(rc, state.width, state.height, work);
            state.last_base.set(Some(POINT {
                x: base.0,
                y: base.1,
            }));
            // #164: the user's drag nudge rides along with the anchor.
            let raw = crate::settings::load_touch_pill_offset();
            let offset = POINT { x: raw.0, y: raw.1 };
            let (px, py) = apply_pill_offset(base, offset, state.width, state.height, work);
            let mut cur = RECT::default();
            let same = GetWindowRect(self.hwnd, &mut cur).is_ok()
                && cur.left == px
                && cur.top == py
                && IsWindowVisible(self.hwnd).as_bool();
            if same {
                return;
            }
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                px,
                py,
                0,
                0,
                SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    }

    /// S1: hide without destroying — visibility is thread-scoped (this
    /// thread lost focus or the foreground). The sync path re-shows the pill
    /// when this thread regains the input context or the foreground.
    pub(crate) fn hide(&self) {
        // SAFETY: Win32 calls on our own window; results ignored by design
        // (a failed hide or release retries on the next sync).
        unsafe {
            // A drag in progress owns the mouse capture: hiding the window
            // must give it back, or the invisible pill keeps routing the
            // mouse. ReleaseCapture fires WM_CAPTURECHANGED, which drops the
            // drag bookkeeping too.
            if GetCapture() == self.hwnd {
                let _ = ReleaseCapture();
            }
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    /// Idle-show position (no strip on screen): near the TSF caret line box
    /// when the service has one (#164), else the foreground window's
    /// bottom-right corner; shifted by the persisted drag offset and clamped
    /// into the TKB-shrunk work area. Keeps the last position when neither
    /// source answers (never regress mid-session — same rule as the strip).
    /// The caret box is the LAST one TSF reported: a mouse click can move the
    /// caret without a layout event, so the pill may lag it by one event.
    pub(crate) fn show_near_foreground(&self, caret: Option<(i32, i32, i32)>) {
        // SAFETY: GWLP_USERDATA holds the PillState box set at window creation and freed at WM_DESTROY; a non-null read always dereferences a valid allocation; UI-thread only.
        unsafe {
            let p = GetWindowLongPtrW(self.hwnd, GWLP_USERDATA);
            if p == 0 {
                return;
            }
            let state = &*(p as *const PillState);
            let fg = GetForegroundWindow();
            let mut fg_rc = RECT::default();
            let have_fg = !fg.0.is_null() && GetWindowRect(fg, &mut fg_rc).is_ok();
            if caret.is_none() && !have_fg {
                return;
            }
            let (ax, ay) = caret
                .map(|(x, top, _)| (x, top))
                .unwrap_or((fg_rc.right, fg_rc.bottom));
            let tkb = (&*state.svc).tkb_rect();
            let work = shrink_for_tkb(work_area_near(ax, ay), tkb);
            let base = pill_idle_base(caret, fg_rc, state.width, state.height, work);
            state.last_base.set(Some(POINT {
                x: base.0,
                y: base.1,
            }));
            let raw = crate::settings::load_touch_pill_offset();
            let offset = POINT { x: raw.0, y: raw.1 };
            let (px, py) = apply_pill_offset(base, offset, state.width, state.height, work);
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                px,
                py,
                state.width,
                state.height,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    }

    pub(crate) fn destroy(self) {
        // SAFETY: Win32 call with local in/out buffers and handles owned by this window/object; failures checked or explicitly ignored by design.
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
        // WM_DESTROY already unhooked the foreground hook; clear the TLS
        // slot last so no callback window remains.
        PILL_SVC.with(|cell| *cell.borrow_mut() = std::ptr::null());
    }
}

/// MSAA caret probe (cascade tier 2 — works in browsers where the raw caret
/// is absent; classic's "MSAA works with Chrome, Firefox etc." path,
/// ufrmPrevW.pas:157-181). Returns (x, bottom, line_height), screen coords.
/// Tries the foreground top-level window first, then the ACTUAL caret
/// window from GUITHREADINFO — CUAS hosts (Illustrator) expose their caret
/// object on the inner editable window, not the frame.
// SAFETY: read-only MSAA caret query with local out-structs; no stored pointer crosses the boundary.
unsafe fn msaa_caret() -> Option<(i32, i32, i32)> {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return None;
        }
        if let Some(v) = msaa_caret_on(fg) {
            return Some(v);
        }
        // Caret window from the GUI thread info (same source raw_caret uses).
        let tid = GetWindowThreadProcessId(fg, None);
        let mut info = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if tid != 0 && GetGUIThreadInfo(tid, &mut info).is_ok() && !info.hwndCaret.0.is_null() {
            return msaa_caret_on(info.hwndCaret);
        }
        None
    }
}

// SAFETY: read-only MSAA caret query with local out-structs; the hwnd is the caller-supplied target.
unsafe fn msaa_caret_on(hwnd: HWND) -> Option<(i32, i32, i32)> {
    unsafe {
        // OBJID_CARET = 0xFFFF0008 (OBJECT_IDENTIFIER(-8)).
        let mut acc: Option<IAccessible> = None;
        AccessibleObjectFromWindow(
            hwnd,
            OBJID_CARET.0 as u32,
            &IAccessible::IID,
            &mut acc as *mut Option<IAccessible> as *mut *mut core::ffi::c_void,
        )
        .ok()?;
        let acc = acc?;
        let (mut x, mut y, mut w, mut h) = (0i32, 0i32, 0i32, 0i32);
        acc.accLocation(&mut x, &mut y, &mut w, &mut h, &VARIANT::from(0i32))
            .ok()?;
        // Degenerate rects (CUAS artifacts) are rejected per RESEARCH §10.2.
        if w <= 0 || h <= 0 {
            return None;
        }
        Some((x, y + h, h))
    }
}

/// Raw caret probe (cascade tier 3 — classic Win32 apps; classic
/// ufrmPrevW.pas:183-223). Returns (x, bottom, line_height), screen coords.
/// A zero-HEIGHT caret rect is tolerated (x/y still locate it) — CUAS apps
/// report empty carets between paints.
// SAFETY: GetGUIThreadInfo with a local out-struct (cbSize set); read-only.
unsafe fn raw_caret() -> Option<(i32, i32, i32)> {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return None;
        }
        let tid = GetWindowThreadProcessId(fg, None);
        let mut info = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if tid == 0 || !GetGUIThreadInfo(tid, &mut info).is_ok() || info.hwndCaret.0.is_null() {
            return None;
        }
        let h = (info.rcCaret.bottom - info.rcCaret.top).max(4);
        let mut pt = POINT {
            x: info.rcCaret.left,
            y: if info.rcCaret.bottom > info.rcCaret.top {
                info.rcCaret.bottom
            } else {
                info.rcCaret.top
            },
        };
        if !ClientToScreen(info.hwndCaret, &mut pt).as_bool() {
            return None;
        }
        Some((pt.x, pt.y, h))
    }
}

/// Mouse-cursor tier (last resort before the generic fallback; classic Avro
/// offered a near-mouse position mode). Always lands somewhere the user is
/// looking — never the window's top-left corner.
// SAFETY: GetCursorPos with a local out-POINT; read-only.
unsafe fn mouse_caret() -> Option<(i32, i32, i32)> {
    unsafe {
        let mut pt = POINT::default();
        if !GetCursorPos(&mut pt).is_ok() {
            return None;
        }
        Some((pt.x, pt.y - 24, pt.y))
    }
}

/// Work area of the monitor nearest the given point (multi-monitor).
/// Falls back to the SPI primary work area, then the full primary screen.
// SAFETY: MonitorFromPoint/GetMonitorInfo with local MONITORINFO (cbSize set); read-only.
unsafe fn work_area_near(x: i32, y: i32) -> RECT {
    unsafe {
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let rc = RECT {
            left: x,
            top: y,
            right: x + 1,
            bottom: y + 1,
        };
        let hmon = MonitorFromRect(&rc, MONITOR_DEFAULTTONEAREST);
        if !hmon.is_invalid() && GetMonitorInfoW(hmon, &mut mi).as_bool() {
            return mi.rcWork;
        }
        get_work_area()
    }
}

/// Pure placement decision (unit-tested): given the caret line
/// (x, top, bottom) in screen coords, the window size, and the monitor work
/// area, return the window's top-left. Default: just below the line; flip
/// ABOVE on bottom overflow; then clamp into the work area on both axes.
fn place_window(x: i32, top: i32, bottom: i32, wnd_w: i32, wnd_h: i32, work: RECT) -> (i32, i32) {
    let mut py = bottom;
    if py + wnd_h > work.bottom {
        py = top - wnd_h; // flip above
    }
    py = py.clamp(work.top, (work.bottom - wnd_h).max(work.top));
    let px = x.clamp(work.left, (work.right - wnd_w).max(work.left));
    (px, py)
}

// SAFETY: MonitorFromWindow/GetMonitorInfo with a local MONITORINFO (cbSize set); read-only.
unsafe fn get_work_area() -> RECT {
    unsafe {
        let mut rc = RECT::default();
        let ok = windows::Win32::UI::WindowsAndMessaging::SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&mut rc as *mut RECT as *mut core::ffi::c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok();
        if !ok {
            rc = RECT {
                left: 0,
                top: 0,
                right: GetSystemMetrics(SM_CXSCREEN),
                bottom: GetSystemMetrics(SM_CYSCREEN),
            };
        }
        rc
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_count_is_page_capacity_without_padding_row() {
        // Deliberate divergence from classic UpdateListHeight: its count+1
        // padding row rendered as a permanently EMPTY row. 0-1 items ->
        // collapsed; N>=2 -> exactly min(N, 8) rows, no padding.
        assert_eq!(visible_row_count(0), 0);
        assert_eq!(visible_row_count(1), 0);
        assert_eq!(visible_row_count(2), 2);
        assert_eq!(visible_row_count(7), 7);
        assert_eq!(visible_row_count(8), 8);
        assert_eq!(visible_row_count(40), 8);
    }

    const WORK: RECT = RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1040,
    };

    #[test]
    fn placement_default_is_below_the_caret_line() {
        // Caret mid-screen, window fits below -> top-left at (x, bottom).
        let (x, y) = place_window(500, 300, 320, 300, 100, WORK);
        assert_eq!((x, y), (500, 320));
    }

    #[test]
    fn placement_flips_above_on_bottom_overflow() {
        // Caret near the bottom: below would overflow -> flip above the line.
        let (x, y) = place_window(500, 980, 1000, 300, 100, WORK);
        assert_eq!((x, y), (500, 980 - 100));
        // Exactly fits below -> no flip (boundary inclusive).
        let (x, y) = place_window(500, 900, 940, 300, 100, WORK);
        assert_eq!((x, y), (500, 940));
    }

    #[test]
    fn placement_clamps_into_the_work_area() {
        // Caret past the right edge -> x clamped so the window fits.
        let (x, _) = place_window(1900, 300, 320, 300, 100, WORK);
        assert_eq!(x, 1920 - 300);
        // Caret off the left edge (negative, multi-monitor artifact).
        let (x, _) = place_window(-80, 300, 320, 300, 100, WORK);
        assert_eq!(x, 0);
        // Work area too short for the window either way: flip triggers
        // (below overflows), then the top clamp catches the negative result.
        let short = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 150,
        };
        let (_, y) = place_window(500, 50, 60, 300, 200, short);
        assert_eq!(y, 0);
    }

    #[test]
    fn tkb_absent_or_empty_leaves_work_area() {
        assert_eq!(shrink_for_tkb(WORK, None), WORK);
        let empty = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        assert_eq!(shrink_for_tkb(WORK, Some(empty)), WORK);
        let flat = RECT {
            left: 0,
            top: 700,
            right: 1920,
            bottom: 700,
        };
        assert_eq!(shrink_for_tkb(WORK, Some(flat)), WORK);
    }

    #[test]
    fn tkb_shrinks_bottom_overlap() {
        // 1080p with the touch keyboard covering the bottom 320px.
        let tkb = RECT {
            left: 0,
            top: 720,
            right: 1920,
            bottom: 1040,
        };
        let shrunk = shrink_for_tkb(WORK, Some(tkb));
        assert_eq!(shrunk.bottom, 720);
        assert_eq!((shrunk.left, shrunk.top, shrunk.right), (0, 0, 1920));
        // A caret at y=650 (below would hit the shrunk bottom 720 for a
        // 100px window) flips above the line instead of under the keyboard.
        let (_, y) = place_window(500, 630, 650, 300, 100, shrunk);
        assert_eq!(y, 630 - 100);
    }

    #[test]
    fn tkb_non_overlapping_leaves_work_area() {
        // Keyboard rect on a different monitor (no intersection).
        let other = RECT {
            left: 1920,
            top: 720,
            right: 3840,
            bottom: 1040,
        };
        assert_eq!(shrink_for_tkb(WORK, Some(other)), WORK);
        // Keyboard above the work area entirely (degenerate).
        let above = RECT {
            left: 0,
            top: -320,
            right: 1920,
            bottom: 0,
        };
        assert_eq!(shrink_for_tkb(WORK, Some(above)), WORK);
    }

    // ---- #133 Ruling C: pill placement decisions + label contract ----------

    #[test]
    fn pill_label_uses_the_bangla_atom() {
        assert_eq!(
            pill_label(),
            format!("{} ⇄ EN", avro_keyboard_parser::bangla::B_A)
        );
        assert!(pill_label().ends_with("EN"));
    }

    #[test]
    fn pill_places_right_of_the_strip() {
        let cand = RECT {
            left: 500,
            top: 300,
            right: 800,
            bottom: 320,
        };
        assert_eq!(place_pill(cand, 68, 22, WORK), (800, 300));
    }

    #[test]
    fn pill_flips_left_of_the_strip_on_right_overflow() {
        // Strip at the right edge: the pill lands LEFT of it, its right
        // edge touching the strip's left edge (no overlap, on screen).
        let cand = RECT {
            left: 1880,
            top: 300,
            right: 1920,
            bottom: 320,
        };
        assert_eq!(place_pill(cand, 68, 22, WORK), (1812, 300));
    }

    #[test]
    fn pill_clamps_into_the_work_area() {
        // Strip near the bottom: y clamps above the work-area bottom.
        let low = RECT {
            left: 500,
            top: 1030,
            right: 800,
            bottom: 1040,
        };
        let (x, y) = place_pill(low, 68, 22, WORK);
        assert_eq!(x, 800);
        assert_eq!(y, 1040 - 22);
    }

    const NO_OFFSET: POINT = POINT { x: 0, y: 0 };

    fn full_foreground() -> RECT {
        RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        }
    }

    #[test]
    fn pill_idle_sits_at_the_foreground_bottom_right() {
        // No caret source yet: the old corner spot is the fallback.
        assert_eq!(
            pill_idle_position(None, full_foreground(), 68, 22, NO_OFFSET, WORK),
            (1920 - 84, 1040 - 38)
        );
        // Tiny window: x floors at the window origin (the -16 inset would
        // go negative), y keeps the bottom inset inside the window
        // (50-22-16 = 12), both clamped into the work area.
        let tiny = RECT {
            left: 10,
            top: 10,
            right: 50,
            bottom: 50,
        };
        assert_eq!(
            pill_idle_position(None, tiny, 68, 22, NO_OFFSET, WORK),
            (10, 12)
        );
    }

    #[test]
    fn pill_idle_follows_the_caret_anchor() {
        // #164: with a TSF caret line box the pill sits just below the
        // line at the caret x, not at the foreground window's corner.
        let caret = Some((500, 300, 320));
        assert_eq!(
            pill_idle_position(caret, full_foreground(), 68, 22, NO_OFFSET, WORK),
            (500, 320)
        );
    }

    #[test]
    fn pill_idle_flips_above_a_caret_at_the_bottom() {
        // Caret near the work-area bottom: below would overflow -> above.
        let caret = Some((500, 1000, 1020));
        assert_eq!(
            pill_idle_position(caret, full_foreground(), 68, 22, NO_OFFSET, WORK),
            (500, 1000 - 22)
        );
    }

    #[test]
    fn pill_idle_applies_the_drag_offset() {
        // The persisted drag nudge shifts the anchor-derived spot.
        let caret = Some((500, 300, 320));
        let offset = POINT { x: 10, y: -5 };
        assert_eq!(
            pill_idle_position(caret, full_foreground(), 68, 22, offset, WORK),
            (510, 315)
        );
    }

    #[test]
    fn pill_idle_clamps_the_offset_into_the_work_area() {
        // A caret at the right edge plus a positive offset still lands on
        // screen (the offset can never push the pill out of the work area).
        let caret = Some((1900, 300, 320));
        let offset = POINT { x: 100, y: 0 };
        assert_eq!(
            pill_idle_position(caret, full_foreground(), 68, 22, offset, WORK),
            (1920 - 68, 320)
        );
        let offset = POINT { x: -5000, y: -5000 };
        assert_eq!(
            pill_idle_position(caret, full_foreground(), 68, 22, offset, WORK),
            (0, 0)
        );
    }

    #[test]
    fn drag_offset_is_relative_to_the_base_and_clamped() {
        let base = (100, 100);
        // A drag fully inside the work area persists verbatim.
        assert_eq!(clamp_drag_offset((50, 50), base, 68, 22, WORK), (50, 50));
        // Dragging past the right/bottom edge clamps so base+offset keeps
        // the whole pill inside the work area.
        assert_eq!(
            clamp_drag_offset((5000, 5000), base, 68, 22, WORK),
            (1920 - 68 - 100, 1040 - 22 - 100)
        );
        // Dragging past the left/top edge clamps to the work-area origin.
        assert_eq!(
            clamp_drag_offset((-500, -500), base, 68, 22, WORK),
            (-100, -100)
        );
    }

    #[test]
    fn pill_menu_hide_forces_bangla_from_english() {
        // #165: hiding the pill removes the touch way back to Bangla, so a
        // hide while English must switch to Bangla - for BOTH commands.
        for cmd in [PillMenuCommand::HideGlobal, PillMenuCommand::HideForApp] {
            let action = decide_pill_menu(cmd, Mode::English);
            assert_eq!(action.language_change, Some(Mode::Bangla));
        }
    }

    #[test]
    fn pill_menu_hide_keeps_the_mode_when_already_bangla() {
        for cmd in [PillMenuCommand::HideGlobal, PillMenuCommand::HideForApp] {
            assert_eq!(decide_pill_menu(cmd, Mode::Bangla).language_change, None);
        }
    }

    #[test]
    fn pill_menu_commands_write_their_own_hidden_list() {
        assert_eq!(
            decide_pill_menu(PillMenuCommand::HideGlobal, Mode::Bangla).write_hidden,
            PillHiddenWrite::Global
        );
        assert_eq!(
            decide_pill_menu(PillMenuCommand::HideForApp, Mode::Bangla).write_hidden,
            PillHiddenWrite::App
        );
    }

    #[test]
    fn exe_file_name_keeps_only_the_lowercased_file_name() {
        assert_eq!(
            exe_file_name(r"C:\Windows\System32\Notepad.EXE"),
            "notepad.exe"
        );
        assert_eq!(exe_file_name("chrome.exe"), "chrome.exe");
        assert_eq!(exe_file_name(""), "");
    }

    #[test]
    fn exe_display_name_keeps_the_original_casing() {
        // The menu label shows the real file name; matching uses the
        // lowercased key, so casing never affects the opt-out decision.
        assert_eq!(
            exe_display_name(r"C:\Program Files\Notepad.EXE"),
            "Notepad.EXE"
        );
        assert_eq!(exe_display_name("chrome.exe"), "chrome.exe");
        assert_eq!(exe_display_name(""), "");
    }

    #[test]
    fn menu_guard_admits_one_menu_at_a_time() {
        // TrackPopupMenu's modal loop re-enters the wndproc: the second
        // WM_APP_PILL_MENU must be refused, and the flag must clear only
        // when the first menu's loop returns.
        let first = MenuOpenGuard::enter();
        assert!(first.is_some());
        assert!(pill_menu_open());
        assert!(MenuOpenGuard::enter().is_none());
        assert!(pill_menu_open()); // the refused entry did not clear it
        drop(first);
        assert!(!pill_menu_open());
        // After the loop returns the next right-click opens again.
        let second = MenuOpenGuard::enter();
        assert!(second.is_some());
        assert!(pill_menu_open());
        drop(second);
        assert!(!pill_menu_open());
    }

    #[test]
    fn pill_hides_only_for_opted_out_apps() {
        // Per-app opt-out: the list holds lowercase exe file names; the
        // foreground exe is matched case-insensitively. An unreadable exe
        // (empty) never matches, so it never hides the pill.
        let apps = vec!["notepad.exe".to_string()];
        assert!(pill_hidden_for_app(&apps, "notepad.exe"));
        assert!(pill_hidden_for_app(&apps, "Notepad.EXE"));
        assert!(!pill_hidden_for_app(&apps, "chrome.exe"));
        assert!(!pill_hidden_for_app(&[], "notepad.exe"));
        assert!(!pill_hidden_for_app(&apps, ""));
    }

    #[test]
    fn pill_show_decision_keeps_an_opted_out_app_hidden() {
        // ONE decision for every show path (sync + the composition-time
        // anchor): the per-app veto sits on top of the foreground/editable
        // rule, so typing in an opted-out app cannot re-show the pill.
        assert!(pill_show_decision(4242, 1000, 4242, 1000, true, false));
        assert!(!pill_show_decision(4242, 1000, 4242, 1000, true, true));
        // The veto never turns an otherwise-hidden pill visible.
        assert!(!pill_show_decision(11, 1000, 99, 2000, true, true));
        // The foreground/editable rule still applies without a veto.
        assert!(!pill_show_decision(11, 1000, 99, 2000, true, false));
        assert!(!pill_show_decision(4242, 1000, 4242, 1000, false, false));
    }

    // ---- #133 S1: pill visibility is thread-scoped -------------------------
    // ---- #24: and requires an editable text context ------------------------

    #[test]
    fn pill_shows_when_its_thread_owns_the_foreground() {
        // Classic app: the TIP thread IS the foreground window's thread.
        assert!(pill_visible(4242, 1000, 4242, 1000, true));
    }

    #[test]
    fn pill_hides_when_another_process_owns_the_foreground() {
        // The QA S1 finding: two Bangla-profile apps must not both show a
        // pill — only the foreground process's pill is visible.
        assert!(!pill_visible(11, 1000, 99, 2000, true));
    }

    #[test]
    fn pill_pid_leg_covers_worker_thread_tips() {
        // TSF-aware hosts run the TIP on a worker thread while the
        // foreground window sits on the app's UI thread (badge_truth pid
        // leg, §badge-announce).
        assert!(pill_visible(11, 1000, 77, 1000, true));
    }

    #[test]
    fn pill_hides_when_the_foreground_is_unreadable() {
        // (0, 0) — no foreground answer: fail closed for VISIBILITY (the
        // pill disappearing is recoverable; a stuck overlay is not).
        assert!(!pill_visible(11, 1000, 0, 0, true));
    }

    #[test]
    fn pill_hides_without_an_editable_text_context() {
        // #24: foreground ownership is NOT a text-input signal — TSF
        // activates on any hwnd focus (image viewers included). A context
        // with no editable range never shows the pill, however well the
        // foreground matches (both the tid and the pid leg).
        assert!(!pill_visible(4242, 1000, 4242, 1000, false));
        assert!(!pill_visible(11, 1000, 77, 1000, false));
        assert!(!pill_visible(11, 1000, 0, 0, false));
    }
}

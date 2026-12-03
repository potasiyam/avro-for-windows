//! Candidate window theming — Win11 first-party IME look: apps-theme
//! dark/light + user accent with auto-contrast selection text. No WinRT:
//! theme from the `AppsUseLightTheme` DWORD, accent from
//! `DwmGetColorizationColor`, live changes from `WM_SETTINGCHANGE`
//! ("ImmersiveColorSet"), `WM_DWMCOLORIZATIONCOLORCHANGED` and
//! `WM_THEMECHANGED` (high-contrast toggle). When Windows high contrast is
//! on, colors come straight from GetSysColor roles instead.
//! Floor: Win10 1809 (light fallback when values are missing).

use windows::Win32::Foundation::COLORREF;
use windows::Win32::Graphics::Dwm::DwmGetColorizationColor;
use windows::Win32::Graphics::Gdi::{
    GetSysColor, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT, COLOR_WINDOW, COLOR_WINDOWTEXT,
};
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTA};
use windows::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Theme {
    Light,
    Dark,
}

/// Resolved colors for one theme pass. COLORREF layout 0x00BBGGRR.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Palette {
    pub bg: COLORREF,
    pub item_text: COLORREF,
    pub caption_text: COLORREF,
    pub badge_text: COLORREF,
    /// 1px line between the caption row and the list.
    pub separator: COLORREF,
    pub selection: COLORREF,
    /// Derived from accent luminance — light accents get dark text.
    pub selection_text: COLORREF,
}

/// rgb(r, g, b) -> COLORREF (0x00BBGGRR).
pub(crate) const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF(((b as u32) << 16) | ((g as u32) << 8) | (r as u32))
}

impl Palette {
    /// Pure color decision — the single place colors are chosen.
    pub(crate) fn resolve(theme: Theme, accent: COLORREF) -> Palette {
        let selection = accent;
        let selection_text = if relative_luminance(accent) > 0.45 {
            rgb(0x1A, 0x1A, 0x1A) // light accent -> dark text
        } else {
            rgb(0xFF, 0xFF, 0xFF) // dark accent -> white text
        };
        match theme {
            Theme::Light => Palette {
                bg: rgb(0xF9, 0xF9, 0xF9),
                item_text: rgb(0x1A, 0x1A, 0x1A),
                caption_text: rgb(0x6E, 0x6E, 0x6E),
                badge_text: rgb(0x9E, 0x9E, 0x9E),
                separator: rgb(0xE3, 0xE3, 0xE3),
                selection,
                selection_text,
            },
            Theme::Dark => Palette {
                bg: rgb(0x2B, 0x2B, 0x2B),
                item_text: rgb(0xFF, 0xFF, 0xFF),
                caption_text: rgb(0x9A, 0x9A, 0x9A),
                badge_text: rgb(0x8A, 0x8A, 0x8A),
                separator: rgb(0x3B, 0x3B, 0x3B),
                selection,
                selection_text,
            },
        }
    }

    /// High-contrast palette: copy the live system-color roles verbatim —
    /// the OS guarantees legibility of the highlight/highlight-text pair.
    /// Design choices: item text, caption text, badge text and the separator
    /// all use COLOR_WINDOWTEXT (HC has no muted greys to preserve).
    pub(crate) fn resolve_high_contrast(c: &HcColors) -> Palette {
        Palette {
            bg: c.bg,
            item_text: c.item_text,
            caption_text: c.caption_text,
            badge_text: c.badge_text,
            separator: c.separator,
            selection: c.selection,
            selection_text: c.selection_text,
        }
    }

    /// Probe the live system state and resolve. High contrast takes priority;
    /// the normal apps-theme + accent path is unchanged when it is off.
    pub(crate) fn system() -> Palette {
        Palette::resolve_system_state(
            is_high_contrast(),
            if apps_use_light_theme() {
                Theme::Light
            } else {
                Theme::Dark
            },
            accent_color(),
            &HcColors::from_syscolors(),
        )
    }

    /// Pure core of `system()`: the high-contrast flag wins over apps-theme
    /// and accent. Split out so the WM_THEMECHANGED re-resolve path is
    /// unit-testable without a live window or an OS-level HC toggle.
    pub(crate) fn resolve_system_state(
        high_contrast: bool,
        theme: Theme,
        accent: COLORREF,
        hc: &HcColors,
    ) -> Palette {
        if high_contrast {
            Palette::resolve_high_contrast(hc)
        } else {
            Palette::resolve(theme, accent)
        }
    }
}

/// The seven high-contrast COLORREF roles, read from GetSysColor. Held in a
/// plain struct so `resolve_high_contrast` stays pure and testable (the Win32
/// reads are isolated in `from_syscolors`).
#[derive(Clone, Copy, Debug)]
pub(crate) struct HcColors {
    pub bg: COLORREF,             // COLOR_WINDOW
    pub item_text: COLORREF,      // COLOR_WINDOWTEXT
    pub caption_text: COLORREF,   // COLOR_WINDOWTEXT
    pub badge_text: COLORREF,     // COLOR_WINDOWTEXT
    pub separator: COLORREF,      // COLOR_WINDOWTEXT
    pub selection: COLORREF,      // COLOR_HIGHLIGHT
    pub selection_text: COLORREF, // COLOR_HIGHLIGHTTEXT
}

impl HcColors {
    /// Snapshot the system colors behind each palette role (COLORREF layout).
    pub(crate) fn from_syscolors() -> HcColors {
        // SAFETY: GetSysColor is a pure index lookup with no out params; all
        // indices are compile-time SYS_COLOR_INDEX constants.
        unsafe {
            let window = COLORREF(GetSysColor(COLOR_WINDOW));
            let window_text = COLORREF(GetSysColor(COLOR_WINDOWTEXT));
            let highlight = COLORREF(GetSysColor(COLOR_HIGHLIGHT));
            let highlight_text = COLORREF(GetSysColor(COLOR_HIGHLIGHTTEXT));
            HcColors {
                bg: window,
                item_text: window_text,
                caption_text: window_text,
                badge_text: window_text,
                separator: window_text,
                selection: highlight,
                selection_text: highlight_text,
            }
        }
    }
}

/// True when Windows high contrast is active. Call-and-probe: any failure
/// (unsupported API, zeroed struct, unset flag) degrades to `false` so the
/// normal light/dark path runs. Never version-gates (Win10 1809 floor).
pub(crate) fn is_high_contrast() -> bool {
    // SAFETY: local HIGHCONTRASTA buffer with cbSize set before the call;
    // SPI_GETHIGHCONTRAST only writes within that struct, and dwFlags is read
    // only after a successful return. HIGHCONTRASTA and HIGHCONTRASTW share
    // the same layout (cbSize/dwFlags + pointer), so the W call is safe here.
    unsafe {
        let mut hc = HIGHCONTRASTA {
            cbSize: std::mem::size_of::<HIGHCONTRASTA>() as u32,
            ..Default::default()
        };
        let ok = SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            hc.cbSize,
            Some(&mut hc as *mut HIGHCONTRASTA as *mut core::ffi::c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok();
        ok && hc.dwFlags.contains(HCF_HIGHCONTRASTON)
    }
}

/// WCAG relative luminance of a COLORREF (0..1).
pub(crate) fn relative_luminance(c: COLORREF) -> f64 {
    fn lin(v: f64) -> f64 {
        if v <= 0.03928 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    }
    let r = lin((c.0 & 0xFF) as f64 / 255.0);
    let g = lin(((c.0 >> 8) & 0xFF) as f64 / 255.0);
    let b = lin(((c.0 >> 16) & 0xFF) as f64 / 255.0);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// Blend `c` toward white by `f` (0.0 = unchanged, 1.0 = white) —
/// hover/track shades without WinRT.
#[cfg(test)]
pub(crate) fn tint(c: COLORREF, f: f64) -> COLORREF {
    let f = f.clamp(0.0, 1.0);
    let ch = |v: u32| -> u32 { v + ((255.0 - v as f64) * f).round() as u32 };
    let r = ch(c.0 & 0xFF);
    let g = ch((c.0 >> 8) & 0xFF);
    let b = ch((c.0 >> 16) & 0xFF);
    COLORREF((b << 16) | (g << 8) | r)
}

/// `HKCU\...\Themes\Personalize:AppsUseLightTheme` (DWORD). Missing or
/// unreadable -> light (the documented fallback).
pub(crate) fn apps_use_light_theme() -> bool {
    let key = windows_registry::CURRENT_USER
        .open("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize")
        .ok();
    match key
        .as_ref()
        .and_then(|k| k.get_u32("AppsUseLightTheme").ok())
    {
        Some(0) => false,
        _ => true,
    }
}

/// User accent via DWM (`DwmGetColorizationColor`, 0xAARRGGBB-ish — alpha
/// masked off, the standard treatment). Failure -> Win11 default blue.
pub(crate) fn accent_color() -> COLORREF {
    // SAFETY: Win32 call with local in/out buffers and handles owned by this window/object; failures checked or explicitly ignored by design.
    unsafe {
        let mut color = 0u32;
        let mut opaque = windows::core::BOOL::default();
        if DwmGetColorizationColor(&mut color, &mut opaque).is_ok() {
            COLORREF(color & 0x00FF_FFFF)
        } else {
            rgb(0x00, 0x78, 0xD7)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn light_and_dark_palettes_differ_and_keep_accent_selection() {
        let accent = rgb(0x00, 0x78, 0xD7);
        let light = Palette::resolve(Theme::Light, accent);
        let dark = Palette::resolve(Theme::Dark, accent);
        assert_ne!(light.bg, dark.bg);
        assert_ne!(light.item_text, dark.item_text);
        // The accent IS the selection in both.
        assert_eq!(light.selection, accent);
        assert_eq!(dark.selection, accent);
    }

    #[test]
    fn selection_text_contrasts_the_accent() {
        // Near-white accent -> dark text; near-black accent -> white text.
        let white_accent = Palette::resolve(Theme::Light, rgb(0xF2, 0xF2, 0xF2));
        let black_accent = Palette::resolve(Theme::Light, rgb(0x10, 0x10, 0x10));
        assert_eq!(white_accent.selection_text, rgb(0x1A, 0x1A, 0x1A));
        assert_eq!(black_accent.selection_text, rgb(0xFF, 0xFF, 0xFF));
        // The Win11 default blue is dark enough for white text.
        let blue = Palette::resolve(Theme::Light, rgb(0x00, 0x78, 0xD7));
        assert_eq!(blue.selection_text, rgb(0xFF, 0xFF, 0xFF));
    }

    #[test]
    fn luminance_and_tint_math() {
        assert!(relative_luminance(rgb(0xFF, 0xFF, 0xFF)) > 0.99);
        assert!(relative_luminance(rgb(0x00, 0x00, 0x00)) < 0.01);
        // Tint moves strictly toward white and is clamped.
        let base = rgb(0x80, 0x80, 0x80);
        assert!(relative_luminance(tint(base, 0.5)) > relative_luminance(base));
        assert_eq!(tint(base, 0.0), base);
        assert_eq!(tint(base, 5.0), rgb(0xFF, 0xFF, 0xFF));
    }

    #[test]
    fn rgb_layout_is_bbggrr() {
        // Blue channel in the high bits of the low 24.
        assert_eq!(rgb(0x00, 0x78, 0xD7).0, 0x00D7_7800);
    }

    #[test]
    fn high_contrast_palette_uses_syscolor_roles() {
        // A mocked HcColors fixture stands in for GetSysColor output. The HC
        // palette must copy these roles verbatim — NOT the AppsUseLightTheme
        // light/dark constants or the DWM accent.
        let fixture = HcColors {
            bg: rgb(0x0A, 0x0B, 0x0C),
            item_text: rgb(0x01, 0x02, 0x03),
            caption_text: rgb(0x04, 0x05, 0x06),
            badge_text: rgb(0x07, 0x08, 0x09),
            separator: rgb(0x0D, 0x0E, 0x0F),
            selection: rgb(0x10, 0x11, 0x12),
            selection_text: rgb(0x13, 0x14, 0x15),
        };
        let pal = Palette::resolve_high_contrast(&fixture);
        assert_eq!(pal.bg, fixture.bg);
        assert_eq!(pal.item_text, fixture.item_text);
        assert_eq!(pal.caption_text, fixture.caption_text);
        assert_eq!(pal.badge_text, fixture.badge_text);
        assert_eq!(pal.separator, fixture.separator);
        assert_eq!(pal.selection, fixture.selection);
        assert_eq!(pal.selection_text, fixture.selection_text);
        // None of these may equal the light/dark theme background constants.
        assert_ne!(pal.bg, Palette::resolve(Theme::Light, fixture.selection).bg);
        assert_ne!(pal.bg, Palette::resolve(Theme::Dark, fixture.selection).bg);
    }

    #[test]
    fn high_contrast_probe_never_panics() {
        // Call-and-probe smoke: SPI_GETHIGHCONTRAST may succeed, fail, or
        // return an unset flag; none of those may panic (COM-callback safe).
        let _ = is_high_contrast();
    }

    #[test]
    fn re_resolve_reflects_high_contrast_toggle() {
        // The WM_THEMECHANGED retheme path goes through `system()`. Its pure
        // core must flip from the apps-theme palette to the HC palette when
        // the SPI_GETHIGHCONTRAST flag toggles — no live window required.
        let accent = rgb(0x00, 0x78, 0xD7);
        let hc = HcColors {
            bg: rgb(0x0A, 0x0B, 0x0C),
            item_text: rgb(0x01, 0x02, 0x03),
            caption_text: rgb(0x04, 0x05, 0x06),
            badge_text: rgb(0x07, 0x08, 0x09),
            separator: rgb(0x0D, 0x0E, 0x0F),
            selection: rgb(0x10, 0x11, 0x12),
            selection_text: rgb(0x13, 0x14, 0x15),
        };

        let light = Palette::resolve_system_state(false, Theme::Light, accent, &hc);
        assert_eq!(light.bg, Palette::resolve(Theme::Light, accent).bg);
        assert_ne!(light.bg, hc.bg);

        let high_contrast = Palette::resolve_system_state(true, Theme::Light, accent, &hc);
        assert_eq!(high_contrast.bg, hc.bg);
        assert_eq!(high_contrast.selection, hc.selection);
        assert_ne!(high_contrast.bg, light.bg);

        // Toggling back restores the apps-theme palette (no stale HC colors).
        let back = Palette::resolve_system_state(false, Theme::Light, accent, &hc);
        assert_eq!(back.bg, light.bg);
        assert_eq!(back.selection, light.selection);
    }
}

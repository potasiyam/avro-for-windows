//! Display attributes for the composition preedit: thin solid underline,
//! default colors, input priority — applied to the composition range via
//! `GUID_PROP_ATTRIBUTE` and served through `ITfDisplayAttributeProvider`
//! (single-element enum). Pattern: MS SampleIME + chewing-tsf.

use windows::core::{implement, ComObjectInner, Result, BOOL, BSTR, GUID};
use windows::Win32::Foundation::{E_INVALIDARG, S_FALSE};
use windows::Win32::UI::TextServices::{
    IEnumTfDisplayAttributeInfo, IEnumTfDisplayAttributeInfo_Impl, ITfDisplayAttributeInfo,
    ITfDisplayAttributeInfo_Impl, TF_ATTR_INPUT, TF_CT_NONE, TF_DA_COLOR, TF_DISPLAYATTRIBUTE,
    TF_LS_SOLID,
};

/// Invented, fixed GUID identifying our input-text attribute.
pub(crate) const DISPLAYATTR_INPUT: GUID = GUID::from_u128(0xc7a4e2b9_3f18_4d5a_8b27_9e6c5a1d04f3);

/// Default look: thin solid underline, input priority; colors deliberately
/// unset — a fixed COLORREF would clash with dark-mode terminals.
fn default_attr() -> TF_DISPLAYATTRIBUTE {
    TF_DISPLAYATTRIBUTE {
        crText: TF_DA_COLOR {
            r#type: TF_CT_NONE,
            ..Default::default()
        },
        crBk: TF_DA_COLOR {
            r#type: TF_CT_NONE,
            ..Default::default()
        },
        lsStyle: TF_LS_SOLID,
        fBoldLine: BOOL(0),
        crLine: TF_DA_COLOR {
            r#type: TF_CT_NONE,
            ..Default::default()
        },
        bAttr: TF_ATTR_INPUT,
    }
}

#[implement(ITfDisplayAttributeInfo)]
pub(crate) struct DisplayAttributeInfo {
    attr: std::cell::RefCell<TF_DISPLAYATTRIBUTE>,
}

impl DisplayAttributeInfo {
    pub(crate) fn new() -> Self {
        Self {
            attr: std::cell::RefCell::new(default_attr()),
        }
    }

    pub(crate) fn interface() -> ITfDisplayAttributeInfo {
        Self::new().into_object().to_interface()
    }
}

impl ITfDisplayAttributeInfo_Impl for DisplayAttributeInfo_Impl {
    fn GetGUID(&self) -> Result<GUID> {
        Ok(DISPLAYATTR_INPUT)
    }

    fn GetDescription(&self) -> Result<BSTR> {
        Ok(BSTR::from("Avro Keyboard input text"))
    }

    fn GetAttributeInfo(&self, pda: *mut TF_DISPLAYATTRIBUTE) -> Result<()> {
        if pda.is_null() {
            return Err(E_INVALIDARG.into());
        }
        // SAFETY: out-pointer null-checked above; writes one valid TF_DISPLAYATTRIBUTE.
        unsafe {
            *pda = *self.attr.borrow();
        }
        Ok(())
    }

    fn SetAttributeInfo(&self, pda: *const TF_DISPLAYATTRIBUTE) -> Result<()> {
        if pda.is_null() {
            return Err(E_INVALIDARG.into());
        }
        // SAFETY: in-pointer null-checked above; reads one valid TF_DISPLAYATTRIBUTE into our Cell.
        unsafe {
            *self.attr.borrow_mut() = *pda;
        }
        Ok(())
    }

    fn Reset(&self) -> Result<()> {
        *self.attr.borrow_mut() = default_attr();
        Ok(())
    }
}

#[implement(IEnumTfDisplayAttributeInfo)]
pub(crate) struct DisplayAttributeEnum {
    pos: std::cell::Cell<u32>,
}

impl DisplayAttributeEnum {
    pub(crate) fn new() -> Self {
        Self {
            pos: std::cell::Cell::new(0),
        }
    }

    pub(crate) fn interface() -> IEnumTfDisplayAttributeInfo {
        Self::new().into_object().to_interface()
    }
}

impl IEnumTfDisplayAttributeInfo_Impl for DisplayAttributeEnum_Impl {
    fn Clone(&self) -> Result<IEnumTfDisplayAttributeInfo> {
        let e = DisplayAttributeEnum {
            pos: std::cell::Cell::new(self.pos.get()),
        };
        Ok(e.into_object().to_interface())
    }

    fn Next(
        &self,
        ulcount: u32,
        rginfo: *mut Option<ITfDisplayAttributeInfo>,
        pcfetched: *mut u32,
    ) -> Result<()> {
        if rginfo.is_null() {
            return Err(E_INVALIDARG.into());
        }
        let mut fetched = 0u32;
        // SAFETY: writes are bounded by ulcount (the caller's array length) and the pointer was null-checked above (COM enumerator contract).
        unsafe {
            while fetched < ulcount && self.pos.get() == 0 {
                *rginfo.add(fetched as usize) = Some(DisplayAttributeInfo::interface());
                self.pos.set(1);
                fetched += 1;
            }
            if !pcfetched.is_null() {
                *pcfetched = fetched;
            }
        }
        // COM enum contract: S_FALSE when fewer than requested were
        // available (a single attribute lives here).
        if fetched == ulcount {
            Ok(())
        } else {
            Err(S_FALSE.into())
        }
    }

    fn Reset(&self) -> Result<()> {
        self.pos.set(0);
        Ok(())
    }

    fn Skip(&self, ulcount: u32) -> Result<()> {
        // S_OK only when the full skip landed inside the list.
        let old = self.pos.get();
        self.pos.set(old.saturating_add(ulcount).min(1));
        if old.saturating_add(ulcount) <= 1 {
            Ok(())
        } else {
            Err(S_FALSE.into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_attr_is_thin_solid_underline_default_colors() {
        let a = default_attr();
        assert_eq!(a.lsStyle, TF_LS_SOLID);
        assert_eq!(a.bAttr, TF_ATTR_INPUT);
        assert_eq!(a.fBoldLine, BOOL(0));
        assert_eq!(a.crText.r#type, TF_CT_NONE);
        assert_eq!(a.crBk.r#type, TF_CT_NONE);
        assert_eq!(a.crLine.r#type, TF_CT_NONE);
    }

    #[test]
    fn info_round_trips_default() {
        let info = DisplayAttributeInfo::interface();
        let mut a = TF_DISPLAYATTRIBUTE::default();
        unsafe {
            info.GetAttributeInfo(&mut a).unwrap();
            assert_eq!(info.GetGUID().unwrap(), DISPLAYATTR_INPUT);
        }
        assert_eq!(a.lsStyle, TF_LS_SOLID);
    }

    #[test]
    fn enum_yields_one_then_s_false() {
        let e = DisplayAttributeEnum::interface();
        let mut out = [None];
        let mut fetched = 0u32;
        unsafe {
            e.Next(&mut out, &mut fetched).unwrap();
        }
        assert_eq!(fetched, 1);
        assert!(out[0].is_some());
        let mut out2 = [None];
        let mut fetched2 = 0u32;
        // The safe wrapper maps S_FALSE to Ok (any non-negative HRESULT);
        // the real signal is fetched == 0 (the COM ABI carries S_FALSE).
        unsafe {
            e.Next(&mut out2, &mut fetched2).unwrap();
        }
        assert_eq!(fetched2, 0);
        assert!(out2[0].is_none());
    }
}

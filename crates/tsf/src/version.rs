//! Minimal version-query COM interface, hung off the existing TIP object.
//!
//! No new CLSID, no registration: `QueryInterface` on the text service
//! created from `CLSID_AVROKEYBOARD` answers `IAvroVersion` too. Callers get
//! the same version string the DLL's VERSIONINFO resource carries.

#![allow(non_snake_case)]

use windows::core::{interface, IUnknown, IUnknown_Vtbl, Result, BSTR};
use windows::Win32::Foundation::E_POINTER;

/// Query the TIP's version without loading VERSIONINFO or touching the
/// registry. `GetVersion` returns a BSTR the caller owns (SysFreeString on
/// release); a null out-pointer fails with `E_POINTER`.
#[interface("D4E5A6B7-8C90-4A1B-9F2E-3C4D5E6F7A80")]
pub(crate) unsafe trait IAvroVersion: IUnknown {
    pub unsafe fn GetVersion(&self, version: *mut BSTR) -> Result<()>;
}

impl IAvroVersion_Impl for crate::service::TextService_Impl {
    unsafe fn GetVersion(&self, version: *mut BSTR) -> Result<()> {
        if version.is_null() {
            return Err(E_POINTER.into());
        }
        // SAFETY: COM out-pointer, null-checked above; writing a BSTR transfers
        // ownership of an allocated string to the caller.
        unsafe {
            *version = BSTR::from(crate::VERSION);
        }
        Ok(())
    }
}

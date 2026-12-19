//! COM registration (DllRegisterServer / DllUnregisterServer): CLSID +
//! `InprocServer32`, the TIP category set, and input profiles. The TSF
//! profile/category tree lives under `HKLM\SOFTWARE\Microsoft\CTF\TIP\{clsid}`
//! (HKCU is not honored there) - regsvr32 must be elevated. A non-elevated
//! (per-user) registration therefore writes only the COM class into HKCU and
//! logs that the profile registration was unavailable: Windows does not
//! consume a per-user TIP profile, so the keyboard is not usable from HKCU
//! alone. The COM CLSID entry may also live under HKCU for a per-user install:
//! COM resolves the merged HKCR view with HKCU ahead of HKLM, so an elevated
//! `regsvr32` run by the user clears a stale per-user entry. (The MSI's
//! deferred CA runs as SYSTEM, where `CURRENT_USER` is SYSTEM's hive - it does
//! not clear the user's entry.) See [`register`] for the in-process cleanup.
//! Packaged (AppContainer) hosts load the DLL only if its path DACL grants
//! ALL APPLICATION PACKAGES — otherwise TSF silently falls back to the base layout.

use windows::core::{Result, GUID};
use windows::Win32::{
    Foundation::RPC_E_CHANGED_MODE,
    System::{
        Com::{
            CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
            COINIT_APARTMENTTHREADED,
        },
        LibraryLoader::GetModuleFileNameW,
    },
    UI::{
        Input::KeyboardAndMouse::HKL,
        TextServices::{
            CLSID_TF_CategoryMgr, CLSID_TF_InputProcessorProfiles, ITfCategoryMgr,
            ITfInputProcessorProfileMgr, GUID_TFCAT_DISPLAYATTRIBUTEPROVIDER,
            GUID_TFCAT_TIPCAP_COMLESS, GUID_TFCAT_TIPCAP_IMMERSIVESUPPORT,
            GUID_TFCAT_TIPCAP_SECUREMODE, GUID_TFCAT_TIPCAP_SYSTRAYSUPPORT,
            GUID_TFCAT_TIPCAP_UIELEMENTENABLED, GUID_TFCAT_TIP_KEYBOARD, TF_INPUTPROCESSORPROFILE,
            TF_PROFILETYPE_INPUTPROCESSOR,
        },
    },
};
use windows_registry::{CURRENT_USER, LOCAL_MACHINE};

use crate::{
    com::module_handle, BANGLA_LANGID, BANGLA_LANGID_LEGACY, CLSID_AVROKEYBOARD, ENGLISH_LANGID,
    PROFILE_AVROKEYBOARD, PROFILE_AVROKEYBOARD_EN,
};

/// COM class key path, identical relative form under either hive:
/// `{HKLM|HKCU}\Software\Classes\CLSID\{clsid}`. Elevated installs write HKLM
/// (all users); a plain per-user install writes HKCU — COM checks both.
const CLSID_REG_PATH: &str = "Software\\Classes\\CLSID\\{48E0917F-240B-4786-B6DF-9C20736E73E8}";

/// CTF's per-TIP tree (profiles + categories; the Categories entries are
/// nested inside it, not in a separate tree). Same form under HKLM and HKCU.
const CTF_TIP_REG_PATH: &str =
    "SOFTWARE\\Microsoft\\CTF\\TIP\\{48E0917F-240B-4786-B6DF-9C20736E73E8}";

/// Profile description shown in Settings > Keyboard / the language bar.
const PROFILE_DESC: &str = "অভ্র";

/// The single category set used by both DllRegisterServer and
/// DllUnregisterServer (register/unregister must never drift). IMMERSIVESUPPORT
/// makes the TIP selectable in packaged hosts, UIELEMENTENABLED unlocks
/// UILess hosts, COMLESS is the packaged-host load path, and
/// DISPLAYATTRIBUTEPROVIDER lets hosts style the preedit.
///
/// #178: `GUID_TFCAT_TIPCAP_INPUTMODECOMPARTMENT` is deliberately NOT listed.
/// That capability describes CJK kana/fullwidth conversion modes; a phonetic
/// Bengali TIP has no such modes and does not watch
/// `GUID_COMPARTMENT_KEYBOARD_INPUTMODE_CONVERSION`. The #172 audit ruled it
/// N/A for transliteration — advertising an unwatched cap is the inconsistency
/// this table now prevents. OPENCLOSE / KEYBOARD_DISABLED are unaffected.
const TIP_CATEGORIES: &[GUID] = &[
    GUID_TFCAT_TIP_KEYBOARD,
    GUID_TFCAT_TIPCAP_IMMERSIVESUPPORT,
    GUID_TFCAT_TIPCAP_UIELEMENTENABLED,
    GUID_TFCAT_TIPCAP_COMLESS,
    GUID_TFCAT_TIPCAP_SYSTRAYSUPPORT,
    GUID_TFCAT_DISPLAYATTRIBUTEPROVIDER,
    GUID_TFCAT_TIPCAP_SECUREMODE,
];

/// Full path of this DLL (module handle captured in DllMain).
fn module_path() -> Result<String> {
    let mut buf = vec![0u16; 1024];
    // SAFETY: local buffer outlives the call; the API writes at most the buffer length passed and returns the length used.
    let len = unsafe { GetModuleFileNameW(Some(module_handle()), &mut buf) };
    if len == 0 {
        return Err(windows::core::Error::from_thread());
    }
    Ok(String::from_utf16_lossy(&buf[..len as usize]))
}

/// Which hive a registration write lands in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RegRoot {
    /// HKLM — elevated (the MSI's regsvr32 runs that way).
    Machine,
    /// HKCU — a plain per-user install; no elevation required.
    User,
}

impl RegRoot {
    fn key(self) -> &'static windows_registry::Key {
        match self {
            RegRoot::Machine => LOCAL_MACHINE,
            RegRoot::User => CURRENT_USER,
        }
    }
}

/// Where registration should write: HKLM when the process is elevated (the
/// MSI's normal regsvr32 path), else the current user's hive. Per-user
/// installs must not require any elevation.
fn write_root() -> RegRoot {
    write_root_from(LOCAL_MACHINE.create(CLSID_REG_PATH).is_ok())
}

/// The hive decision, split from the probe so it can be tested: a process
/// that can create the machine CLSID key registers machine-wide, anything
/// else (a standard user, or the MSI's impersonated per-user CA) registers
/// in its own hive.
fn write_root_from(machine_writable: bool) -> RegRoot {
    if machine_writable {
        RegRoot::Machine
    } else {
        RegRoot::User
    }
}

/// True when a per-user `InprocServer32` value points somewhere other than the
/// DLL just registered machine-wide. COM merges `HKCU\Software\Classes` into
/// HKCR AHEAD of `HKLM\Software\Classes`, so such a leftover wins at activation
/// and loads the old binary. Windows paths are case-insensitive.
fn hkcu_is_stale(existing: Option<&str>, registered: &str) -> bool {
    existing.is_some_and(|p| !p.eq_ignore_ascii_case(registered))
}

fn register() -> Result<()> {
    crate::alog!("DllRegisterServer: begin");
    let dll_path = module_path()?;
    crate::alog!("DllRegisterServer: module path resolved: {dll_path}");

    // Which hive this process can write decides how much of a registration it
    // can make: the TSF profile/category store is machine-wide, the COM class
    // is not.
    let root = write_root();

    // The TSF profile/category registration is machine-wide (RegisterProfile
    // writes HKLM and returns ACCESS_DENIED without elevation). A per-user
    // registration - the MSI's impersonated CA, or a user-run regsvr32 - must
    // not abort on that: the COM class registration below is still real and
    // is all the user hive can hold. Machine-wide registration keeps every
    // failure fatal, as before.
    match register_tsf(&dll_path) {
        Ok(()) => {}
        Err(e) if root == RegRoot::User => {
            crate::alog!("DllRegisterServer: per-user registration - TSF profile/category registration unavailable: {e}");
        }
        Err(e) => return Err(e),
    }

    // CLSID + InprocServer32 - COM activation. HKLM when this process is
    // elevated, HKCU when it is the impersonated installing user.
    let clsid_key = root.key().create(CLSID_REG_PATH)?;
    clsid_key.set_string("", "Avro Keyboard TSF Text Service")?;
    let inproc = clsid_key.create("InprocServer32")?;
    inproc.set_string("", &dll_path)?;
    inproc.set_string("ThreadingModel", "Apartment")?;

    // A per-user CLSID entry shadows the machine-wide one at activation
    // (HKCR merges HKCU before HKLM). After an elevated write, drop a stale
    // per-user InprocServer32 for OUR CLSID only so it cannot keep loading an
    // old DLL. Best effort, like the unregister cleanup: a locked key must not
    // fail an otherwise-complete install.
    if root == RegRoot::Machine {
        let hkcu_inproc = format!("{CLSID_REG_PATH}\\InprocServer32");
        let existing = CURRENT_USER
            .open(&hkcu_inproc)
            .ok()
            .and_then(|k| k.get_string("").ok());
        if hkcu_is_stale(existing.as_deref(), &dll_path) {
            crate::alog!("DllRegisterServer: removed stale HKCU InprocServer32");
            let _ = CURRENT_USER.remove_tree(&hkcu_inproc);
        }
    }
    Ok(())
}

fn register_tsf(dll_path: &str) -> Result<()> {
    let description = PROFILE_DESC
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect::<Vec<u16>>();
    let icon = dll_path
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect::<Vec<u16>>();

    // TSF profile/category registration FIRST - strictly admin-only
    // (RegisterProfile returns ACCESS_DENIED non-elevated). The caller decides
    // whether a failure is fatal: machine-wide it is, while a per-user
    // registration still writes its COM class below.
    // SAFETY: COM call on an interface obtained/validated above in the same function; out-params are locals; failures are handled, never unwrapped.
    unsafe {
        let profile_mgr: ITfInputProcessorProfileMgr =
            CoCreateInstance(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER)?;
        let register_profile = |langid: u16, profile: &GUID| -> Result<()> {
            profile_mgr.RegisterProfile(
                &CLSID_AVROKEYBOARD,
                langid,
                profile,
                &description,
                &icon,
                0,
                HKL::default(),
                0,
                false,
                // dwFlags MUST be 0: TF_IPP_CAPS_* bits here make
                // RegisterProfile return S_OK while persisting NOTHING to
                // HKLM CTF\TIP. Caps are advertised via RegisterCategory
                // below instead.
                0,
            )
        };
        // The Bangla profile under BOTH bn-BD (0x0845, default) and bn-IN
        // (0x0445, legacy — existing enables keep working), plus the
        // English/latin fallback profile. The en-US registration is
        // INTENTIONAL (#130): it is this IME's own Latin-mode profile under
        // the en-US language, not stray registry state — the uninstall
        // round-trip asserts both its presence after install and its absence
        // after uninstall to pin that contract.
        register_profile(BANGLA_LANGID, &PROFILE_AVROKEYBOARD)?;
        crate::alog!("DllRegisterServer: profile bn-BD (0x0845) registered");
        register_profile(BANGLA_LANGID_LEGACY, &PROFILE_AVROKEYBOARD)?;
        crate::alog!("DllRegisterServer: profile bn-IN (0x0445) registered");
        register_profile(ENGLISH_LANGID, &PROFILE_AVROKEYBOARD_EN)?;
        crate::alog!("DllRegisterServer: profile en-US (0x0409) registered");

        // In-process visibility probe: catches S_OK-but-not-persisted
        // behavior (caps bits in dwFlags suppress the HKLM write entirely).
        let mut probe = TF_INPUTPROCESSORPROFILE::default();
        let visible = profile_mgr
            .GetProfile(
                TF_PROFILETYPE_INPUTPROCESSOR,
                BANGLA_LANGID,
                &CLSID_AVROKEYBOARD,
                &PROFILE_AVROKEYBOARD,
                HKL::default(),
                &mut probe,
            )
            .is_ok()
            && probe.langid == BANGLA_LANGID;
        crate::alog!("DllRegisterServer: TSF sees bn-BD profile immediately: {visible}");

        let category_mgr: ITfCategoryMgr =
            CoCreateInstance(&CLSID_TF_CategoryMgr, None, CLSCTX_INPROC_SERVER)?;
        for guid in TIP_CATEGORIES {
            category_mgr.RegisterCategory(&CLSID_AVROKEYBOARD, guid, &CLSID_AVROKEYBOARD)?;
        }
    }
    Ok(())
}

// SAFETY: registration/unregistration COM calls (profile manager) on interfaces created in the same function; every failure path is handled — the registry cleanup is best-effort by design (AGENTS uninstall gotcha).
fn unregister() -> Result<()> {
    unsafe {
        // API unregister is best-effort: UnregisterProfile returns E_FAIL
        // whenever TSF still tracks the profile for any user. The registry
        // cleanup below is the real workhorse.
        let profile_mgr: Result<ITfInputProcessorProfileMgr> =
            CoCreateInstance(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER);
        if let Ok(profile_mgr) = profile_mgr {
            for (langid, profile) in [
                (BANGLA_LANGID, &PROFILE_AVROKEYBOARD),
                (BANGLA_LANGID_LEGACY, &PROFILE_AVROKEYBOARD),
                (ENGLISH_LANGID, &PROFILE_AVROKEYBOARD_EN),
            ] {
                let _ = profile_mgr.UnregisterProfile(&CLSID_AVROKEYBOARD, langid, profile, 0);
            }
        }
        let category_mgr: Result<ITfCategoryMgr> =
            CoCreateInstance(&CLSID_TF_CategoryMgr, None, CLSCTX_INPROC_SERVER);
        if let Ok(category_mgr) = category_mgr {
            for guid in TIP_CATEGORIES {
                let _ =
                    category_mgr.UnregisterCategory(&CLSID_AVROKEYBOARD, guid, &CLSID_AVROKEYBOARD);
            }
        }
    }
    // Deterministic cleanup of the registry trees we own — in whichever hive
    // they live (per-machine HKLM or per-user HKCU). Missing keys are fine.
    let _ = LOCAL_MACHINE.remove_tree(CTF_TIP_REG_PATH);
    let _ = LOCAL_MACHINE.remove_tree(CLSID_REG_PATH);
    let _ = CURRENT_USER.remove_tree(CTF_TIP_REG_PATH);
    let _ = CURRENT_USER.remove_tree(CLSID_REG_PATH);
    Ok(())
}

#[no_mangle]
pub extern "system" fn DllRegisterServer() -> i32 {
    // SAFETY: apartment initialization for COM use on a thread that may not be TSF-initialized; paired CoUninitialize runs on every path.
    let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let own = hr.0 >= 0;
    if !own && hr != RPC_E_CHANGED_MODE {
        return hr.0;
    }
    let result = register().err().map(|e| e.code().0).unwrap_or(0);
    if own {
        // SAFETY: paired with the CoInitializeEx in this function on every return path.
        unsafe { CoUninitialize() };
    }
    result
}

#[no_mangle]
pub extern "system" fn DllUnregisterServer() -> i32 {
    // SAFETY: apartment initialization for COM use on a thread that may not be TSF-initialized; paired CoUninitialize runs on every path.
    let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let own = hr.0 >= 0;
    if !own && hr != RPC_E_CHANGED_MODE {
        return hr.0;
    }
    let result = unregister().err().map(|e| e.code().0).unwrap_or(0);
    if own {
        unsafe { CoUninitialize() };
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::TextServices::GUID_TFCAT_TIPCAP_INPUTMODECOMPARTMENT;

    /// Only a per-user entry pointing at a DIFFERENT DLL is stale: an
    /// identical path (any case) is not, and no entry means nothing to remove.
    #[test]
    fn stale_per_user_registration_is_a_different_path() {
        let ours = "C:\\Program Files\\Avro\\AvroKeyboard.dll";
        assert!(!hkcu_is_stale(None, ours));
        assert!(!hkcu_is_stale(Some(ours), ours));
        assert!(!hkcu_is_stale(
            Some("c:\\program files\\avro\\avrokeyboard.DLL"),
            ours
        ));
        assert!(hkcu_is_stale(
            Some("C:\\Users\\u\\AppData\\Local\\Avro\\AvroKeyboard.dll"),
            ours
        ));
    }

    /// The hive follows what the process can write, not a hard-coded HKLM:
    /// the MSI's per-user registration runs impersonated (no elevation) and
    /// must land in HKCU, while the normal SYSTEM CA stays on HKLM.
    #[test]
    fn hive_follows_writability_of_the_machine_key() {
        assert_eq!(write_root_from(true), RegRoot::Machine);
        assert_eq!(write_root_from(false), RegRoot::User);
    }

    /// #178: the TIP must not advertise a capability it does not honor.
    /// INPUTMODECOMPARTMENT describes CJK kana/fullwidth conversion; a
    /// phonetic transliteration TIP has no such modes and does not watch
    /// `GUID_COMPARTMENT_KEYBOARD_INPUTMODE_CONVERSION` (the #172 audit ruling).
    #[test]
    fn inputmode_conversion_cap_is_not_advertised() {
        assert!(
            !TIP_CATEGORIES.contains(&GUID_TFCAT_TIPCAP_INPUTMODECOMPARTMENT),
            "an unwatched INPUTMODECOMPARTMENT cap was the #178 finding"
        );
        for cap in [
            GUID_TFCAT_TIP_KEYBOARD,
            GUID_TFCAT_TIPCAP_IMMERSIVESUPPORT,
            GUID_TFCAT_TIPCAP_UIELEMENTENABLED,
            GUID_TFCAT_TIPCAP_COMLESS,
            GUID_TFCAT_TIPCAP_SYSTRAYSUPPORT,
            GUID_TFCAT_DISPLAYATTRIBUTEPROVIDER,
            GUID_TFCAT_TIPCAP_SECUREMODE,
        ] {
            assert!(
                TIP_CATEGORIES.contains(&cap),
                "missing advertised category {cap:?}"
            );
        }
    }
}

//! COM server entry points and the `IClassFactory` implementation.
//!
//! `DllMain` captures the module handle (needed to resolve the DLL path for
//! `RegisterProfile` and, later, resource loading). `DllGetClassObject` hands
//! out a `ClassFactory`; `DllCanUnloadNow` honors an outstanding-lock count.

use std::ffi::c_void;
use std::sync::atomic::{AtomicI32, AtomicPtr, Ordering};
use std::sync::OnceLock;

use windows::core::{
    implement, ComObjectInner, ComObjectInterface, IUnknown, Interface, Ref, Result, GUID, HRESULT,
    PCWSTR,
};
use windows::Win32::{
    Foundation::{CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, E_POINTER, HMODULE, TRUE},
    System::{
        Com::{CoLockObjectExternal, IClassFactory, IClassFactory_Impl},
        LibraryLoader::{
            GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
            GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
        },
        SystemServices::DLL_PROCESS_ATTACH,
    },
};

use crate::service::TextService;

/// Module handle of this DLL, captured on `DLL_PROCESS_ATTACH`.
static G_HINSTANCE: AtomicPtr<c_void> = AtomicPtr::new(core::ptr::null_mut());

/// Outstanding class-factory lock count (`LockServer`); nonzero keeps the
/// DLL resident.
static G_LOCKS: AtomicI32 = AtomicI32::new(0);

/// Live TextService COM objects (counted in the TextService constructor /
/// Drop). `DllCanUnloadNow` must NEVER say S_OK while one exists: our
/// objects leave advised sinks in MSCTF and a registered window class —
/// an idle-heuristic unload would land the next COM callback in freed code.
pub(crate) static G_OBJECTS: AtomicI32 = AtomicI32::new(0);

/// Module handle of this DLL: the `DllMain`-captured base when it exists,
/// otherwise the base resolved from an address inside this module.
///
/// The fallback covers contexts where `DllMain` never runs (the test
/// executable), so callers never have to carry a second resolver.
pub(crate) fn module_handle() -> HMODULE {
    let stored = HMODULE(G_HINSTANCE.load(Ordering::Relaxed));
    if !stored.0.is_null() {
        return stored;
    }
    static RESOLVED: OnceLock<isize> = OnceLock::new();
    let raw = *RESOLVED.get_or_init(|| {
        // SAFETY: FROM_ADDRESS resolves OUR module from an address inside it
        // (no name lookup); UNCHANGED_REFCOUNT avoids pinning the DLL after
        // unload.
        unsafe {
            let addr = (module_handle as fn() -> HMODULE) as *const () as usize as *const u16;
            let mut module = HMODULE::default();
            GetModuleHandleExW(
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS
                    | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                PCWSTR(addr),
                &mut module,
            )
            .ok()
            .map(|_| module.0 as isize)
            .unwrap_or(0)
        }
    });
    HMODULE(raw as _)
}

#[no_mangle]
extern "system" fn DllMain(
    hmodule: *mut c_void,
    ul_reason_for_call: u32,
    _reserved: *const c_void,
) -> i32 {
    if ul_reason_for_call == DLL_PROCESS_ATTACH && G_HINSTANCE.load(Ordering::Relaxed).is_null() {
        G_HINSTANCE.store(hmodule, Ordering::Relaxed);
    }
    TRUE.0
}

#[no_mangle]
extern "system" fn DllGetClassObject(
    rclsid: *const GUID,
    riid: *const GUID,
    ppv_obj: *mut *mut c_void,
) -> HRESULT {
    if ppv_obj.is_null() || riid.is_null() {
        return E_POINTER;
    }
    // SAFETY: caller-supplied pointer, null-checked before the dereference (COM contract).
    if unsafe { !rclsid.is_null() && *rclsid == crate::CLSID_AVROKEYBOARD } {
        let factory: IUnknown = ClassFactory::new().into_object().into_interface();
        unsafe { factory.query(riid, ppv_obj) }
    } else {
        CLASS_E_CLASSNOTAVAILABLE
    }
}

#[no_mangle]
extern "system" fn DllCanUnloadNow() -> HRESULT {
    if G_LOCKS.load(Ordering::SeqCst) == 0 && G_OBJECTS.load(Ordering::SeqCst) == 0 {
        HRESULT(0) // S_OK
    } else {
        HRESULT(1) // S_FALSE — objects/sinks alive; unloading would dangle
    }
}

#[implement(IClassFactory)]
struct ClassFactory;

impl ClassFactory {
    fn new() -> ClassFactory {
        ClassFactory
    }
}

impl IClassFactory_Impl for ClassFactory_Impl {
    fn CreateInstance(
        &self,
        _punkouter: Ref<'_, IUnknown>,
        riid: *const GUID,
        ppvobject: *mut *mut c_void,
    ) -> Result<()> {
        if !_punkouter.is_null() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        let text_service: IUnknown = TextService::new().into_object().into_interface();
        // SAFETY: IClassFactory::CreateInstance out-contract - riid/ppvobject are the caller's pointers validated by the generated QI; text_service is a strong local reference.
        unsafe {
            text_service.query(riid, ppvobject).ok()?;
        }
        Ok(())
    }

    fn LockServer(&self, flock: windows::core::BOOL) -> Result<()> {
        if flock.as_bool() {
            G_LOCKS.fetch_add(1, Ordering::SeqCst);
        } else {
            G_LOCKS.fetch_sub(1, Ordering::SeqCst);
        }
        // SAFETY: lock/unlock of our own live class-factory object per the IClassFactory::LockServer contract.
        unsafe { CoLockObjectExternal(self.as_interface_ref(), flock.as_bool(), true) }
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::c_void;

    use windows::core::{IUnknown, Interface, BSTR, GUID};
    use windows::Win32::{
        System::Com::CoInitializeEx,
        UI::TextServices::{
            ITfCompartmentEventSink, ITfDisplayAttributeProvider, ITfFnGetLinguisticAlternates,
            ITfFunction, ITfFunctionProvider, ITfTextInputProcessor, ITfTextInputProcessorEx,
        },
    };

    /// Drive DllGetClassObject + IClassFactory::CreateInstance directly to
    /// validate the generated `*_Impl` vtables. No CoCreateInstance test:
    /// the harness links this cdylib as rlib AND the registered DLL loads
    /// into the same process — two copies of the same code, access violation.
    #[test]
    fn factory_vtable() {
        unsafe {
            let hr = CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
            assert!(hr.0 >= 0);

            let mut ppv: *mut c_void = std::ptr::null_mut();
            let hr = super::DllGetClassObject(
                &crate::CLSID_AVROKEYBOARD,
                &windows::Win32::System::Com::IClassFactory::IID,
                &mut ppv,
            );
            assert!(hr.0 >= 0, "DllGetClassObject failed: 0x{:08X}", hr.0);
            let factory: windows::Win32::System::Com::IClassFactory =
                windows::Win32::System::Com::IClassFactory::from_raw(ppv);

            let svc: ITfTextInputProcessorEx =
                factory.CreateInstance(None).expect("CreateInstance failed");
            let base: ITfTextInputProcessor = svc
                .cast()
                .expect("QI for base ITfTextInputProcessor failed");
            let _unknown: IUnknown = base.cast().expect("QI for IUnknown failed");
            // The service object must expose the compartment sink and the
            // display-attribute provider on the same COM identity (hosts QI
            // for these at Activate/compose).
            let _: ITfDisplayAttributeProvider = svc
                .cast()
                .expect("QI for ITfDisplayAttributeProvider failed");
            let _: ITfCompartmentEventSink =
                svc.cast().expect("QI for ITfCompartmentEventSink failed");
            // The TIP itself is the function provider + function; hosts
            // reach the search provider through it.
            let _: ITfFunctionProvider = svc.cast().expect("QI for ITfFunctionProvider failed");
            let _: ITfFunction = svc.cast().expect("QI for ITfFunction failed");
            // #134: the same COM identity answers the version query (no new
            // class or registration).
            let version: crate::version::IAvroVersion =
                svc.cast().expect("QI for IAvroVersion failed");
            let mut reported = BSTR::new();
            version
                .GetVersion(&mut reported)
                .expect("GetVersion failed");
            assert_eq!(reported.to_string(), crate::VERSION);

            windows::Win32::System::Com::CoUninitialize();
        }
    }

    /// #174: hosts' "Options…" menus ask the function provider for
    /// `GUID_NULL + IID_ITfFnConfigure`; the dispatch must hand back a live
    /// object whose `Show` drives the SAME settings-exe resolution + spawn
    /// chain as ShowHelp (recorder seam — a test must never really
    /// CreateProcess the settings GUI).
    #[test]
    fn fn_configure_get_function_show_spawns_settings_exe() {
        use std::path::PathBuf;
        use std::sync::Mutex;
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::TextServices::{
            ITfFnConfigure, ITfFnSearchCandidateProvider, ITfFnShowHelp,
        };

        static RECORDED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
        fn record(path: &std::path::Path) -> std::io::Result<()> {
            RECORDED.lock().unwrap().push(path.to_path_buf());
            Ok(())
        }

        unsafe {
            let hr = CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
            assert!(hr.0 >= 0);

            // Hermetic layout: shipped `config\AvroKeyboardConfig.exe` under a
            // fake install dir; the seam pins resolution there and records
            // spawns instead of launching.
            let root =
                std::env::temp_dir().join(format!("avro-fnconfigure-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            let dll_dir = root.join("install");
            let shipped = dll_dir.join("config").join("AvroKeyboardConfig.exe");
            std::fs::create_dir_all(shipped.parent().expect("shipped has a parent"))
                .expect("create temp install dir");
            std::fs::write(&shipped, b"stub").expect("write stub exe");
            let _seam = crate::search_provider::test_seam::install(dll_dir.clone(), record);

            let mut ppv: *mut c_void = std::ptr::null_mut();
            let hr = super::DllGetClassObject(
                &crate::CLSID_AVROKEYBOARD,
                &windows::Win32::System::Com::IClassFactory::IID,
                &mut ppv,
            );
            assert!(hr.0 >= 0, "DllGetClassObject failed: 0x{:08X}", hr.0);
            let factory: windows::Win32::System::Com::IClassFactory =
                windows::Win32::System::Com::IClassFactory::from_raw(ppv);
            let svc: ITfTextInputProcessorEx =
                factory.CreateInstance(None).expect("CreateInstance failed");
            let provider: ITfFunctionProvider =
                svc.cast().expect("QI for ITfFunctionProvider failed");

            // The configure branch must answer — the red this test was
            // written against is the E_NOINTERFACE fall-through.
            let configure = provider
                .GetFunction(&windows::core::GUID::zeroed(), &ITfFnConfigure::IID)
                .expect("GetFunction must serve ITfFnConfigure for hosts' Options menus");
            let configure: ITfFnConfigure = configure
                .cast()
                .expect("returned object must QI to ITfFnConfigure");
            let f: ITfFunction = configure.cast().expect("ITfFunction base must QI");
            assert_eq!(
                f.GetDisplayName().unwrap(),
                "Avro Keyboard Settings",
                "#174 display name"
            );

            configure
                .Show(HWND::default(), 0x0445, &windows::core::GUID::zeroed())
                .expect("Show is best-effort and must return cleanly");
            let recorded = RECORDED.lock().unwrap();
            assert_eq!(
                recorded.as_slice(),
                [shipped],
                "Show must spawn the resolved settings exe (shipped-first order)"
            );
            drop(recorded);

            // The dispatch set is extended, not replaced: the ShowHelp and
            // search-provider branches must still answer.
            let _ = provider
                .GetFunction(&windows::core::GUID::zeroed(), &ITfFnShowHelp::IID)
                .expect("ShowHelp branch must stay live");
            let _ = provider
                .GetFunction(
                    &windows::core::GUID::zeroed(),
                    &ITfFnSearchCandidateProvider::IID,
                )
                .expect("search-provider branch must stay live");

            windows::Win32::System::Com::CoUninitialize();
            let _ = std::fs::remove_dir_all(&root);
        }
    }

    /// #181 (red-first): `GetFunction(GUID_NULL, IID_ITfFnGetLinguisticAlternates)`
    /// must serve an alternates provider for hosts that only probe that IID.
    /// MS documents the interface as the EITHER/OR alternative to the search
    /// provider we already ship — the sibling `search_provider.rs` path stays
    /// byte-identical. Before the provider lands this dispatch falls through
    /// to E_NOINTERFACE (service.rs GetFunction tail).
    #[test]
    fn factory_service_serves_linguistic_alternates() {
        unsafe {
            let hr = CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
            assert!(hr.0 >= 0);

            let mut ppv: *mut c_void = std::ptr::null_mut();
            let hr = super::DllGetClassObject(
                &crate::CLSID_AVROKEYBOARD,
                &windows::Win32::System::Com::IClassFactory::IID,
                &mut ppv,
            );
            assert!(hr.0 >= 0, "DllGetClassObject failed: 0x{:08X}", hr.0);
            let factory: windows::Win32::System::Com::IClassFactory =
                windows::Win32::System::Com::IClassFactory::from_raw(ppv);
            let svc: ITfTextInputProcessorEx =
                factory.CreateInstance(None).expect("CreateInstance failed");
            let provider: ITfFunctionProvider =
                svc.cast().expect("QI for ITfFunctionProvider failed");

            let function = provider
                .GetFunction(&GUID::zeroed(), &ITfFnGetLinguisticAlternates::IID)
                .expect(
                    "GetFunction(GUID_NULL, IID_ITfFnGetLinguisticAlternates) must return an object",
                );
            let alternates: ITfFnGetLinguisticAlternates = function
                .cast()
                .expect("returned object must QI for ITfFnGetLinguisticAlternates");
            assert_eq!(
                alternates.GetDisplayName().unwrap(),
                "Avro Keyboard alternates"
            );

            windows::Win32::System::Com::CoUninitialize();
        }
    }
}

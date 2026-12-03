//! On-demand touch-keyboard (TabTip) control and presence — issue #188.
//! The tray menu toggles TabTip via the undocumented `ITipInvocation` COM
//! interface (the `UIHostNoLaunch` class), falls back to spawning
//! `tabtip.exe /ManualLaunch`, reports presence through the SUPPORTED
//! `IFrameworkInputPane::Location` API, and pushes the TKB layout
//! preference once per English→Bangla entry (config crate's pure registry
//! half + the TabTip restart owned here).

use avro_keyboard_config::probe;
use windows::core::{Interface, Result, GUID};
use windows::Win32::Foundation::{HWND, RECT, RPC_E_CHANGED_MODE};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_HANDLER, CLSCTX_INPROC_SERVER,
    CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Shell::IFrameworkInputPane;
use windows::Win32::UI::WindowsAndMessaging::GetDesktopWindow;

// `ITipInvocation` has no windows-rs metadata (undocumented interface), so
// it is declared here in the EXACT generated-bindings shape
// (define_interface! + interface_hierarchy! + vtbl struct) — the call goes
// through the same type-safe vtable path as bound interfaces, never a
// hand-rolled offset call (AGENTS.md "no hand-rolled COM vtables" rule).
// Reference: superuser.com/q/1720607, stackoverflow.com/q/38774139
// (validated by the S19/S20 probe rows).
windows_core::imp::define_interface!(
    ITipInvocation,
    ITipInvocation_Vtbl,
    0x37c994e7_432b_4834_a2f7_dce1f13b834b
);
windows_core::imp::interface_hierarchy!(ITipInvocation, windows_core::IUnknown);
// COM names are PascalCase by contract (the windows crate allows
// non_snake_case crate-wide for exactly this reason).
#[allow(non_snake_case)]
impl ITipInvocation {
    pub unsafe fn Toggle(&self, hwnd: HWND) -> Result<()> {
        unsafe { (Interface::vtable(self).Toggle)(Interface::as_raw(self), hwnd).ok() }
    }
}
#[repr(C)]
#[allow(non_snake_case)]
pub struct ITipInvocation_Vtbl {
    pub base__: windows_core::IUnknown_Vtbl,
    pub Toggle: unsafe extern "system" fn(*mut core::ffi::c_void, HWND) -> windows_core::HRESULT,
}

/// `UIHostNoLaunch` — the TabTip invocation server class (undocumented).
const CLSID_UI_HOST_NO_LAUNCH: GUID = GUID::from_u128(0x4ce576fa_83dc_4f88_951c_9d0782b4e376);
/// `FrameworkInputPane` — the supported `IFrameworkInputPane` server (the
/// CLSID constant is not bound in windows-rs 0.62).
const CLSID_FRAMEWORK_INPUT_PANE: GUID = GUID::from_u128(0xd5120aa3_46ba_44c5_822d_ca8092c1fc72);

/// Initialize COM on the calling thread if not already done (fail-open:
/// S_FALSE means already initialized on this thread, RPC_E_CHANGED_MODE
/// means initialized in a different apartment — both tolerated, mirroring
/// config `switch.rs::init_com`).
fn init_com() {
    // SAFETY: apartment initialization for COM use on the host's UI thread (already STA for the activation sink); no CoUninitialize pairing is done on purpose — the apartment outlives every call here.
    unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if hr.is_ok() || hr == RPC_E_CHANGED_MODE {
            // OK
        }
    }
}

/// Toggle the touch keyboard: the undocumented `ITipInvocation::Toggle`
/// first, `tabtip.exe /ManualLaunch` as the fallback. Returns whether any
/// path succeeded.
pub(crate) fn toggle() -> bool {
    init_com();
    // SAFETY: COM creation with local GUID constants; Toggle goes through the declared vtbl on the validated interface and only passes the desktop-window handle value.
    let com: Result<()> = unsafe {
        let tip: Result<ITipInvocation> = CoCreateInstance(
            &CLSID_UI_HOST_NO_LAUNCH,
            None,
            CLSCTX_INPROC_HANDLER | CLSCTX_LOCAL_SERVER,
        );
        match tip {
            Ok(tip) => tip.Toggle(GetDesktopWindow()),
            Err(e) => Err(e),
        }
    };
    match com {
        Ok(()) => {
            probe("tabtip: COM toggle ok");
            true
        }
        Err(e) => {
            // 0x80040154 (REGDB_E_CLASSNOTREG) is expected on some Win11
            // builds — the fallback spawn covers them.
            probe(&format!(
                "tabtip: COM toggle failed ({e}) — trying tabtip.exe"
            ));
            spawn_tabtip_manual_launch()
        }
    }
}

/// Is the touch-keyboard (input pane) currently showing? Supported API:
/// `IFrameworkInputPane::Location` — an empty rect means not showing.
/// `None` = COM failure (caller treats the state as unknown).
pub(crate) fn is_visible() -> Option<bool> {
    init_com();
    // SAFETY: COM creation with a local GUID; Location writes into a local RECT out-param.
    let pane: IFrameworkInputPane =
        unsafe { CoCreateInstance(&CLSID_FRAMEWORK_INPUT_PANE, None, CLSCTX_INPROC_SERVER).ok()? };
    let rect = unsafe { pane.Location().ok()? };
    Some(!rect_is_empty(rect))
}

/// Empty-rect test matching `candidate_window.rs::shrink_for_tkb`
/// semantics (`right <= left || bottom <= top` is empty — the all-zero
/// desktop baseline included). Pure: unit-tested.
pub(crate) fn rect_is_empty(r: RECT) -> bool {
    r.right <= r.left || r.bottom <= r.top
}

/// `<root>\Common Files\Microsoft Shared\ink\TabTip.exe`, resolved against
/// the given Program Files roots (native first, x86 fallback — the same
/// order as tools/tkb-probe.ps1). Pure path builder + file check:
/// unit-tested with synthetic roots.
fn tabtip_exe_from(
    pf: Option<&std::path::Path>,
    pf86: Option<&std::path::Path>,
) -> Option<std::path::PathBuf> {
    const REST: [&str; 4] = ["Common Files", "Microsoft Shared", "ink", "TabTip.exe"];
    pf.iter()
        .chain(pf86.iter())
        .map(|root| REST.iter().fold((*root).to_path_buf(), |p, s| p.join(s)))
        .find(|p| p.is_file())
}

/// Locate TabTip.exe via the real Program Files environment variables.
fn tabtip_exe() -> Option<std::path::PathBuf> {
    tabtip_exe_from(
        std::env::var_os("ProgramFiles")
            .map(std::path::PathBuf::from)
            .as_deref(),
        std::env::var_os("ProgramFiles(x86)")
            .map(std::path::PathBuf::from)
            .as_deref(),
    )
}

/// Fallback path: launch `tabtip.exe /ManualLaunch` directly (args array,
/// no shell). Returns whether the exe was found and spawned.
fn spawn_tabtip_manual_launch() -> bool {
    let Some(exe) = tabtip_exe() else {
        probe("tabtip: TabTip.exe not found under Program Files");
        return false;
    };
    match std::process::Command::new(&exe)
        .arg("/ManualLaunch")
        .spawn()
    {
        Ok(child) => {
            // Detached by design: TabTip outlives the toggle and we never
            // wait on it; dropping the handle leaks nothing on Windows.
            drop(child);
            probe(&format!("tabtip: spawned {} /ManualLaunch", exe.display()));
            true
        }
        Err(e) => {
            probe(&format!("tabtip: spawn {} failed: {e}", exe.display()));
            false
        }
    }
}

/// One-shot EN→BN layout push (#188): write the agreed TKB preference
/// DWORDs (config crate, pure registry) and restart TabTip so it re-reads
/// them. Called once per English→Bangla entry by the host's badge path.
pub(crate) fn sync_layout_for_bangla() {
    let restarted = avro_keyboard_config::touch_keyboard::sync_if_needed(restart_tabtip);
    probe(if restarted {
        "tabtip: layout preference synced (TabTip restarted)"
    } else {
        "tabtip: layout preference already in sync — no restart"
    });
}

/// Kill TabTip so it re-reads the preference hive, then re-launch it — but
/// ONLY when taskkill actually found the process (a machine without a
/// running TabTip needs no relaunch). Args array, no shell.
fn restart_tabtip() {
    let killed = std::process::Command::new("taskkill")
        .args(["/IM", "TabTip.exe", "/F"])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    if killed {
        probe("tabtip: killed for preference re-read — relaunching");
        spawn_tabtip_manual_launch();
    } else {
        probe("tabtip: not running — no relaunch needed");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_rect_table() {
        let r = |left: i32, top: i32, right: i32, bottom: i32| RECT {
            left,
            top,
            right,
            bottom,
        };
        // All-zero: the Location() desktop baseline (probe "pane showing NO").
        assert!(rect_is_empty(r(0, 0, 0, 0)));
        // Degenerate point and inverted edges (right < left / bottom < top).
        assert!(rect_is_empty(r(10, 10, 10, 10)));
        assert!(rect_is_empty(r(10, 10, 5, 20)));
        assert!(rect_is_empty(r(10, 10, 20, 5)));
        // A docked pane shape is the only non-empty case.
        assert!(!rect_is_empty(r(0, 800, 1280, 1080)));
    }

    /// Unique throwaway root (same manual setup/teardown style as
    /// main.rs::settings_resolution_tests — no tempfile dev-dependency).
    fn temp_root(tag: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|t| t.as_nanos())
            .unwrap_or(0);
        let d = std::env::temp_dir().join(format!(
            "avro-host-tabtip-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&d).expect("create temp root");
        d
    }

    fn write_tabtip_stub(root: &std::path::Path) -> std::path::PathBuf {
        let exe = root
            .join("Common Files")
            .join("Microsoft Shared")
            .join("ink")
            .join("TabTip.exe");
        std::fs::create_dir_all(exe.parent().expect("stub has a parent"))
            .expect("create stub dirs");
        std::fs::write(&exe, b"stub").expect("write stub");
        exe
    }

    #[test]
    fn tabtip_exe_prefers_the_native_program_files() {
        let root = temp_root("pf");
        let pf = root.join("PF");
        let pf86 = root.join("PF86");
        let native = write_tabtip_stub(&pf);
        write_tabtip_stub(&pf86);
        let got = tabtip_exe_from(Some(&pf), Some(&pf86)).expect("candidate found");
        assert_eq!(got, native, "native PF must win over the x86 root");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn tabtip_exe_falls_back_to_x86() {
        let root = temp_root("x86");
        let pf = root.join("PF");
        let pf86 = root.join("PF86");
        std::fs::create_dir_all(&pf).expect("create empty native PF");
        let x86 = write_tabtip_stub(&pf86);
        let got = tabtip_exe_from(Some(&pf), Some(&pf86)).expect("candidate found");
        assert_eq!(got, x86, "x86 root must answer when native has no TabTip");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn tabtip_exe_none_when_both_absent() {
        let root = temp_root("none");
        let pf = root.join("PF");
        let pf86 = root.join("PF86");
        std::fs::create_dir_all(&pf).expect("create empty native PF");
        std::fs::create_dir_all(&pf86).expect("create empty x86 PF");
        // Real-but-empty roots: also catches a wrong path join, not just
        // the trivial None/None case.
        assert!(tabtip_exe_from(Some(&pf), Some(&pf86)).is_none());
        assert!(tabtip_exe_from(None, None).is_none());
        let _ = std::fs::remove_dir_all(&root);
    }
}

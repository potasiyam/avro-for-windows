//! Installer-side code for the Avro Keyboard MSI (`crates/installer/wix`).
//!
//! The MSI registers the TSF DLL with an ELEVATED deferred `regsvr32` custom
//! action (#36 architecture review, section E item 3): `regsvr32` runs as
//! SYSTEM and loads `AvroKeyboard.dll` - and every DLL it imports - out of
//! the install folder. A folder a standard user can write is therefore
//! SYSTEM code execution. `main.wxs` pins the folder under Program Files (no
//! `ConfigurableDirectory`, no directory dialog) and the `VerifyInstallDir`
//! custom action here re-checks the RESOLVED path at run time, because a
//! public directory property can still be overridden on the `msiexec`
//! command line (`INSTALLFOLDER=...`) - a pin in the .wxs alone cannot stop
//! that.
//!
//! The path check is plain `std` (no dependencies) and unit-tested on every
//! platform; the MSI entry point is Windows-only.
//!
//! The install-scope dialog selects the hive for that TSF registration: all
//! users keeps the elevated SYSTEM action on HKLM, me-only runs the same
//! action impersonated so it lands in the installing user's HKCU.
//! `SetRegistrationScope` normalizes the choice and derives the hive the
//! deferred commands use; see [`Scope`].

use std::path::{Component, Path, PathBuf};

/// Fails unless `install_dir` is a STRICT descendant of `program_files`.
///
/// This is the security check behind `VerifyInstallDir`: the elevated TSF
/// registration loads code out of `install_dir`, so it must never be a
/// folder a standard user controls. Both paths are normalized first
/// (canonicalized when they exist on disk, lexically otherwise) and
/// compared component by component, case-insensitively - a plain string
/// prefix test would accept `C:\Program FilesEvil` and `C:\Program
/// Files\..\Users\me`.
///
/// Two residuals are documented, not checked: a folder whose ACLs let a
/// standard user write (a permissions bug, not a path one), and on a fresh
/// install a junction already under `program_files` that points at a
/// user-writable folder - the lexical compare cannot see it, but creating
/// one needs an admin, who can bypass this guard anyway.
pub fn check_install_dir(install_dir: &Path, program_files: &Path) -> Result<(), String> {
    let (install, root) = normalize_pair(install_dir, program_files);
    if is_strict_descendant(&install, &root) {
        Ok(())
    } else {
        Err(format!(
            "Avro Keyboard must be installed under {} - {} is not allowed.",
            program_files.display(),
            install_dir.display()
        ))
    }
}

/// Normalize both sides the SAME way: canonicalize only when BOTH paths
/// exist (canonicalize resolves junctions, 8.3 short names and symlinks, but
/// it fails on a path that is not there yet - a fresh install's folder - so
/// mixing a canonicalized root with a lexical install dir would compare a
/// `\\?\` path against a plain one and reject a legitimate install).
fn normalize_pair(a: &Path, b: &Path) -> (PathBuf, PathBuf) {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => (a, b),
        _ => (lexical(a), lexical(b)),
    }
}

/// Absolute, `.`/`..`-collapsed form of `path`, without touching the disk.
fn lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            // `..` never climbs above the root: `PathBuf::pop` on `C:\` is a
            // no-op, so `C:\..\..\Windows` stays `C:\Windows`.
            Component::Prefix(_) | Component::RootDir => out.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(part) => out.push(part),
        }
    }
    out
}

fn is_strict_descendant(child: &Path, parent: &Path) -> bool {
    let mut child_parts = child.components();
    let mut parent_parts = parent.components().peekable();
    // An empty root would match everything - never let that through.
    if parent_parts.peek().is_none() {
        return false;
    }
    for parent_part in parent_parts {
        match child_parts.next() {
            Some(child_part) if component_eq(child_part, parent_part) => {}
            _ => return false,
        }
    }
    // Strictly deeper: the root itself is not an install folder.
    child_parts.next().is_some()
}

/// Windows path comparison is case-insensitive; ASCII case folding is the
/// conservative approximation (an exotic non-ASCII case variant fails
/// closed, i.e. the install is refused rather than allowed).
fn component_eq(a: Component<'_>, b: Component<'_>) -> bool {
    let (a, b) = (
        a.as_os_str().to_string_lossy(),
        b.as_os_str().to_string_lossy(),
    );
    a.eq_ignore_ascii_case(b.as_ref())
}

/// Which hive the TSF registration targets, from the install-scope choice
/// (`AVRO_TSF_SCOPE`, set by AvroScopeDlg in main.wxs).
///
/// The FILE payload is always per-machine (Program Files, #81). Only the TSF
/// registration follows this choice - and TSF's own profile registration is
/// machine-wide (`RegisterProfile` writes HKLM and needs elevation), so the
/// user-hive mode can hold the COM class registration but not a TIP profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// HKLM - every user. The default, and what a silent install (no dialog,
    /// no property) gets, so the dialog-less behavior is exactly the old one.
    AllUsers,
    /// HKCU of the installing user.
    MeOnly,
}

impl Scope {
    /// Parse the public property. Only an explicit "me" selects the user
    /// hive: empty and every unrecognized value stay all-users, so a typo or
    /// a command-line value can never produce a half-configured per-user
    /// registration.
    pub fn from_property(raw: &str) -> Scope {
        if raw.trim().eq_ignore_ascii_case("me") {
            Scope::MeOnly
        } else {
            Scope::AllUsers
        }
    }

    /// The normalized property value `SetRegistrationScope` writes back.
    pub fn property(self) -> &'static str {
        match self {
            Scope::AllUsers => "all",
            Scope::MeOnly => "me",
        }
    }

    /// The hive the registration CAs and their verify steps address.
    pub fn hive(self) -> &'static str {
        match self {
            Scope::AllUsers => "HKLM",
            Scope::MeOnly => "HKCU",
        }
    }
}

/// The facts the guard reads out of the MSI session to tell "someone is
/// installing into a fresh folder" apart from "we are upgrading, repairing
/// or removing an existing install".
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Session {
    /// The MSI `ACTION` property: INSTALL, REPAIR, REMOVE (ADMIN never reaches
    /// the guard - the sequence condition excludes it). Recorded for
    /// diagnostics only: `disposition()` does not branch on it (a repair is an
    /// install over an existing product, covered by `installed`; a REMOVE
    /// session is recognised by `remove`).
    pub action: String,
    /// `REMOVE` is set while the product is uninstalled, including the OLD
    /// product's removal inside a major upgrade.
    pub remove: bool,
    /// `UPGRADINGPRODUCTCODE` carries the OLD product's code - set on the new
    /// install while it upgrades over it.
    pub upgrading: bool,
    /// `Installed` - the SAME product code is already installed (reinstall).
    pub installed: bool,
    /// The RESOLVED `INSTALLFOLDER` this run would install into.
    pub install_folder: String,
    /// `InstallLocation` recorded by the installed product this run touches
    /// (the OLD product on an upgrade, the session's own product on a repair
    /// or reinstall); empty when there is none or it could not be read.
    pub install_location: String,
}

/// True when the resolved `INSTALLFOLDER` is the folder the installed product
/// already lives in.
///
/// Both sides are trimmed, trailing separators are dropped and the compare is
/// ASCII case-insensitive (Windows paths are). An EMPTY `install_location` is
/// never a match: `ARPINSTALLLOCATION` is authored as `[INSTALLFOLDER]` in
/// `main.wxs`, so our own installs always record it - an empty value means the
/// product or the attribute could not be read, and that must fail closed
/// rather than compare equal to an empty folder.
///
/// This is a trimmed, case-folded STRING compare, NOT a path normalization:
/// `C:\Program Files\Avro Keyboard\.\x\..` does not match the recorded
/// location and is refused. That direction is deliberate (fail closed) - do
/// not "fix" it by normalizing paths.
pub fn same_install_folder(install_folder: &str, install_location: &str) -> bool {
    fn normalized(folder: &str) -> &str {
        folder.trim().trim_end_matches(['\\', '/'])
    }
    let location = normalized(install_location);
    !location.is_empty() && normalized(install_folder).eq_ignore_ascii_case(location)
}

/// What a rejected install dir means for this run.
#[derive(Debug, PartialEq, Eq)]
pub enum Disposition {
    /// Fresh install: nothing of ours is installed yet, so refusing is safe
    /// and the user can pick the pinned folder instead.
    Refuse,
    /// Upgrade, repair or reinstall of an existing install: continue. The
    /// folder is CHECKED to be the one the product already lives in
    /// (`same_install_folder`) - refusing would leave the user unable to
    /// upgrade or repair without uninstalling first - and skipping the
    /// registration is worse: a major upgrade removes the old product (and
    /// unregisters its TIP) before the new files arrive. A folder that is not
    /// the recorded one falls through to `Refuse`.
    ContinueExisting,
    /// Uninstall: remove the files, but run no code out of the folder.
    /// `regsvr32 /u` LOADS the DLL as SYSTEM, so a folder that no longer
    /// passes the check must not reach it. The TIP registration is then left
    /// behind - which beats a product that cannot be removed at all.
    ContinueWithoutCode,
}

impl Session {
    /// What a rejected install dir means for this run.
    ///
    /// `UPGRADINGPRODUCTCODE`, `Installed` and `ACTION` are public properties,
    /// so an existing-install claim is not enough: the resolved
    /// `INSTALLFOLDER` must also equal the installed product's recorded
    /// `InstallLocation`, or `msiexec /i new.msi
    /// INSTALLFOLDER=C:\Users\me\evil` over an existing install would
    /// continue, install there and still run `regsvr32` as SYSTEM on it.
    pub fn disposition(&self) -> Disposition {
        if self.remove {
            return Disposition::ContinueWithoutCode;
        }
        // ACTION is public like REMOVE, but it is NOT consulted here: a
        // repair is an install over an existing product, so it is covered by
        // `installed` - and `installed` is only believed when the machine
        // confirms the product (`installed_is_real`). `ACTION=REPAIR` alone
        // cannot bypass anything, because nothing is installed then.
        if (self.upgrading || self.installed)
            && same_install_folder(&self.install_folder, &self.install_location)
        {
            Disposition::ContinueExisting
        } else {
            Disposition::Refuse
        }
    }
}

/// The Package `UpgradeCode` of this product. It MUST equal the `UpgradeCode`
/// on the Package element in `crates/installer/wix/main.wxs`; the
/// `upgrade_code_matches_the_wix_source` test pins the two together so they
/// cannot drift apart silently.
pub const OUR_UPGRADE_CODE: &str = "15C15F08-0128-4527-87EB-6BBD27BB758F";

/// Compares a GUID read out of the MSI with ours: surrounding whitespace is
/// ignored, one leading `{` and one trailing `}` are stripped from each side
/// (MSI writes codes with braces, the registry without, and a hand-typed
/// property may be either), and the hex digits compare case-insensitively.
/// An empty `carried` code is never a match - a product attribute that could
/// not be read must fail closed, not compare equal to an empty constant.
pub fn same_upgrade_code(carried: &str, ours: &str) -> bool {
    fn bare(code: &str) -> &str {
        let code = code.trim();
        let code = code.strip_prefix('{').unwrap_or(code);
        code.strip_suffix('}').unwrap_or(code)
    }
    let (carried, ours) = (bare(carried), bare(ours));
    !carried.is_empty() && carried.eq_ignore_ascii_case(ours)
}

/// A public property is NOT evidence: `UPGRADINGPRODUCTCODE` and `REMOVE` can
/// be passed on the msiexec command line and survive when the installer never
/// overwrites them, which would flip a fresh install into the "continue"
/// branches and run `regsvr32` as SYSTEM on an attacker-chosen folder. Trust
/// them only when the machine agrees: the carried product code is a product
/// that actually exists here (`MsiQueryProductStateW` > 0; -1 absent,
/// -2 unknown), and - because ANY installed product's code can be read from
/// the Uninstall keys and named instead - that product's `UpgradeCode` is
/// ours, which proves it is OUR product family and not an unrelated install.
/// The `REMOVE` property is likewise believed only for a product that is
/// installed (the OLD product's removal inside a major upgrade is such a
/// session).
///
/// The `UpgradeCode` match still does not prove the named product is OUR
/// install: a standard user can install a per-user MSI without elevation and
/// its author sets any `UpgradeCode`, so `all_users` must say the product is
/// per-machine (`ALLUSERS` is `"1"` - the installer resets it to `1` in the
/// per-machine context and to an empty string in the per-user one). Our
/// package is `Scope="perMachine"` (`main.wxs`), and only an administrator
/// can create a per-machine product, so a real upgrade always satisfies this
/// and a per-user impostor can never.
pub fn upgrading_is_real(
    claimed: bool,
    old_product_state: i32,
    old_upgrade_code: &str,
    old_all_users: &str,
) -> bool {
    claimed
        && old_product_state > 0
        && same_upgrade_code(old_upgrade_code, OUR_UPGRADE_CODE)
        && old_all_users == "1"
}

/// `Installed` is public and command-line settable, so it is believed only
/// while `MsiQueryProductStateW` on the session's own `ProductCode` confirms
/// the product is installed (> 0; -1 absent, -2 unknown, 0 no install).
/// INSTALLSTATE_ADVERTISED also satisfies `> 0`, but an advertised product
/// has no files and no `InstallLocation`, so the folder comparison refuses it
/// later; the test stays `> 0` rather than `== 5` so no real install state is
/// misread as absent.
pub fn installed_is_real(claimed: bool, self_product_state: i32) -> bool {
    claimed && self_product_state > 0
}

/// `ACTION` is normally installer-set, but public properties can also come in
/// on the command line (`ACTION=ADMIN` is the documented admin install), so a
/// spoofed `ACTION=REMOVE` is possible. It is believed unconditionally anyway:
/// that path runs NO code out of the folder (only `RemoveFiles`), so the worst
/// a spoof achieves is skipping the TIP unregistration - the same residual a
/// real uninstall from an unsafe folder leaves (see `ContinueWithoutCode`).
/// That rests on the installer's own remove semantics plus the sequence
/// authored in main.wxs, not on this function: `ACTION=REMOVE` sets
/// `REMOVE=ALL`, which marks every component absent, so the file actions
/// copy nothing - and `RegisterTsfDll` there is conditioned `NOT Installed`
/// while `UnregisterTsfDll`/`DisableTIP` are the only CAs a REMOVE schedules.
/// The `REMOVE` property is public and only believed while the product is
/// installed.
pub fn remove_is_real(action: &str, remove_property: &str, installed: bool) -> bool {
    action == "REMOVE" || (installed && !remove_property.is_empty())
}

#[cfg(windows)]
mod ca {
    use super::Disposition;
    use std::path::Path;

    /// `MSIHANDLE` is `unsigned long` in msi.h - 32-bit on every supported
    /// architecture.
    type MsiHandle = u32;

    const ERROR_SUCCESS: u32 = 0;
    const ERROR_MORE_DATA: u32 = 234;
    const ERROR_INSTALL_FAILURE: u32 = 1603;
    const INSTALLMESSAGE_ERROR: u32 = 0x0100_0000;
    const INSTALLMESSAGE_WARNING: u32 = 0x0200_0000;

    /// Set by the guard when an uninstall runs from a folder that no longer
    /// passes the check: the sequence skips `UnregisterTsfDll` on it.
    const UNSAFE_PROPERTY: &str = "AVRO_INSTALLDIR_UNSAFE";

    // Raw msi.dll imports: the crate is a workspace "portable" member (tested
    // on ubuntu in ci.yml) and a `windows` crate dependency would break that
    // classification for five functions.
    #[link(name = "msi")]
    extern "system" {
        fn MsiGetPropertyW(
            handle: MsiHandle,
            name: *const u16,
            value: *mut u16,
            len: *mut u32,
        ) -> u32;
        fn MsiSetPropertyW(handle: MsiHandle, name: *const u16, value: *const u16) -> u32;
        fn MsiGetProductInfoW(
            product: *const u16,
            attribute: *const u16,
            value: *mut u16,
            len: *mut u32,
        ) -> u32;
        fn MsiQueryProductStateW(product: *const u16) -> i32;
        fn MsiCreateRecord(fields: u32) -> MsiHandle;
        fn MsiRecordSetStringW(record: MsiHandle, field: u32, value: *const u16) -> u32;
        fn MsiProcessMessage(handle: MsiHandle, message_type: u32, record: MsiHandle) -> u32;
        fn MsiCloseHandle(handle: MsiHandle) -> u32;
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// Read an MSI property; empty string when it is unset or unreadable.
    fn property(handle: MsiHandle, name: &str) -> String {
        let name = wide(name);
        // One call into a real buffer: in the sandbox install this CA read
        // both INSTALLFOLDER and ProgramFiles64Folder as empty although the
        // session log shows them set, so the null-buffer two-call pattern is
        // not reliable on every Windows build. Grow only when the API says
        // the buffer was too small.
        let mut buffer = vec![0u16; 2048];
        let mut len = buffer.len() as u32;
        // `len` is in/out: on entry the buffer size in wchars, on return the
        // required size EXCLUDING the terminator (ERROR_MORE_DATA) or the
        // written length (ERROR_SUCCESS) - hence the `+ 1` resize below. Do
        // not "simplify" this back into a null-buffer size probe.
        let mut rc =
            unsafe { MsiGetPropertyW(handle, name.as_ptr(), buffer.as_mut_ptr(), &mut len) };
        if rc == ERROR_MORE_DATA {
            buffer.resize(len as usize + 1, 0);
            let mut len = buffer.len() as u32;
            rc = unsafe { MsiGetPropertyW(handle, name.as_ptr(), buffer.as_mut_ptr(), &mut len) };
            if rc != ERROR_SUCCESS {
                return String::new();
            }
            buffer.truncate(len as usize);
        } else if rc != ERROR_SUCCESS {
            return String::new();
        } else {
            buffer.truncate(len as usize);
        }
        String::from_utf16_lossy(&buffer)
    }

    /// Read an installed product's attribute (e.g. `UpgradeCode` for a product
    /// code); empty string when the product or attribute is unknown. Same
    /// one-call-then-grow pattern as `property`: the two-call size probe is
    /// not reliable on every Windows build.
    fn product_info(product: &str, attribute: &str) -> String {
        let (product, attribute) = (wide(product), wide(attribute));
        let mut buffer = vec![0u16; 128];
        let mut len = buffer.len() as u32;
        let mut rc = unsafe {
            MsiGetProductInfoW(
                product.as_ptr(),
                attribute.as_ptr(),
                buffer.as_mut_ptr(),
                &mut len,
            )
        };
        if rc == ERROR_MORE_DATA {
            buffer.resize(len as usize + 1, 0);
            let mut len = buffer.len() as u32;
            rc = unsafe {
                MsiGetProductInfoW(
                    product.as_ptr(),
                    attribute.as_ptr(),
                    buffer.as_mut_ptr(),
                    &mut len,
                )
            };
            if rc != ERROR_SUCCESS {
                return String::new();
            }
            buffer.truncate(len as usize);
        } else if rc != ERROR_SUCCESS {
            return String::new();
        } else {
            buffer.truncate(len as usize);
        }
        String::from_utf16_lossy(&buffer)
    }

    fn report(handle: MsiHandle, message_type: u32, message: &str) {
        unsafe {
            let record = MsiCreateRecord(2);
            if record == 0 {
                return;
            }
            let message = wide(message);
            MsiRecordSetStringW(record, 1, message.as_ptr());
            MsiProcessMessage(handle, message_type, record);
            MsiCloseHandle(record);
        }
    }

    fn set_property(handle: MsiHandle, name: &str, value: &str) {
        let (name, value) = (wide(name), wide(value));
        unsafe {
            MsiSetPropertyW(handle, name.as_ptr(), value.as_ptr());
        }
    }

    /// Entry point of the `VerifyInstallDir` custom action in main.wxs
    /// (`DllEntry="VerifyInstallDir"`): 0 lets the run continue, 1603 aborts
    /// it after the error message has been shown/logged.
    #[no_mangle]
    #[allow(non_snake_case)]
    pub extern "system" fn VerifyInstallDir(handle: MsiHandle) -> u32 {
        let install_dir = property(handle, "INSTALLFOLDER");
        let mut program_files = property(handle, "ProgramFiles64Folder");
        if program_files.is_empty() {
            // Only a 32-bit package has no ProgramFiles64Folder - this MSI is
            // never one, but an unresolvable root must not silently pass.
            program_files = property(handle, "ProgramFilesFolder");
        }
        let action = property(handle, "ACTION");
        let upgrade_code = property(handle, "UPGRADINGPRODUCTCODE");
        let product_code = property(handle, "ProductCode");
        // Command-line-settable properties are not evidence of an upgrade, a
        // reinstall or an uninstall: ask the machine about the product codes
        // they carry. Any installed product's code (readable from the
        // Uninstall keys) can be named in UPGRADINGPRODUCTCODE, so that is
        // believed only when the named product's UpgradeCode is ours; the
        // `Installed` property likewise only when MsiQueryProductStateW on
        // the session's own ProductCode says the product is really here.
        let old_state = if upgrade_code.is_empty() {
            0
        } else {
            let code = wide(&upgrade_code);
            unsafe { MsiQueryProductStateW(code.as_ptr()) }
        };
        let self_state = if product_code.is_empty() {
            0
        } else {
            let code = wide(&product_code);
            unsafe { MsiQueryProductStateW(code.as_ptr()) }
        };
        let installed =
            super::installed_is_real(!property(handle, "Installed").is_empty(), self_state);
        let upgrading = super::upgrading_is_real(
            !upgrade_code.is_empty(),
            old_state,
            &if old_state > 0 {
                product_info(&upgrade_code, "UpgradeCode")
            } else {
                String::new()
            },
            &if old_state > 0 {
                product_info(&upgrade_code, "ALLUSERS")
            } else {
                String::new()
            },
        );
        // InstallLocation of the product this run would touch: the OLD
        // product on a real upgrade, otherwise the session's own product (a
        // repair or reinstall). product_info is empty when the product or the
        // attribute is unknown, which same_install_folder treats as no match
        // (fail closed) - ARPINSTALLLOCATION is authored for every install of
        // ours, so a real existing install always has it.
        let install_location = if upgrading {
            product_info(&upgrade_code, "InstallLocation")
        } else if installed {
            product_info(&product_code, "InstallLocation")
        } else {
            String::new()
        };
        let session = super::Session {
            remove: super::remove_is_real(&action, &property(handle, "REMOVE"), installed),
            upgrading,
            installed,
            action,
            install_folder: install_dir.clone(),
            install_location,
        };
        let outcome = if install_dir.is_empty() || program_files.is_empty() {
            Err("Avro Keyboard: the install directory could not be resolved - refusing to run the TSF registration. Pass INSTALLFOLDER=<installed folder under Program Files> on the msiexec command line.".to_string())
        } else {
            super::check_install_dir(Path::new(&install_dir), Path::new(&program_files))
        };
        // A caller can pre-set the public AVRO_INSTALLDIR_UNSAFE property on
        // the msiexec command line, and the sequence keys on it to skip the
        // unregistration - so a pre-set value would leave an orphaned TIP on a
        // legitimate uninstall. Reset it so only THIS CA's decision survives;
        // the ContinueWithoutCode branch below sets it again.
        set_property(handle, UNSAFE_PROPERTY, "");
        match (outcome, session.disposition()) {
            (Ok(()), _) => ERROR_SUCCESS,
            (Err(message), Disposition::Refuse) => {
                report(handle, INSTALLMESSAGE_ERROR, &message);
                ERROR_INSTALL_FAILURE
            }
            (Err(message), Disposition::ContinueWithoutCode) => {
                // Uninstall: still remove the files, but keep regsvr32 /u (a
                // SYSTEM load of the DLL) away from the folder.
                set_property(handle, UNSAFE_PROPERTY, "1");
                report(
                    handle,
                    INSTALLMESSAGE_WARNING,
                    &format!(
                        "{message} Skipping the TSF unregistration - the registration is left in place; remove it manually if this folder is not yours."
                    ),
                );
                ERROR_SUCCESS
            }
            (Err(message), Disposition::ContinueExisting) => {
                // Upgrade/repair of an existing install: never block it, but
                // say so in the log - the folder is the one the product
                // already lives in and the registration must still run.
                // RESIDUAL RISK: on a major upgrade from a legacy
                // custom-folder install this is the one branch where the
                // guard fails yet RegisterTsfDll still regsvr32's as SYSTEM
                // from a non-ProgramFiles folder. The folder is verified to
                // equal the recorded InstallLocation of a per-machine
                // product carrying our UpgradeCode, so it can only be a
                // folder an admin previously chose - but the load happens.
                report(handle, INSTALLMESSAGE_WARNING, &message);
                ERROR_SUCCESS
            }
        }
    }

    /// Entry point of the `SetRegistrationScope` custom action in main.wxs
    /// (`DllEntry="SetRegistrationScope"`): normalizes the public
    /// `AVRO_TSF_SCOPE` property the scope dialog's radio group writes, and
    /// derives `AVRO_TSF_HIVE` for the deferred registration commands.
    ///
    /// It is IMMEDIATE and sequenced before InstallInitialize, so the deferred
    /// actions are scheduled with the final values even when the dialog is
    /// skipped (silent install: the property's default is all-users).
    #[no_mangle]
    #[allow(non_snake_case)]
    pub extern "system" fn SetRegistrationScope(handle: MsiHandle) -> u32 {
        let scope = super::Scope::from_property(&property(handle, "AVRO_TSF_SCOPE"));
        set_property(handle, "AVRO_TSF_SCOPE", scope.property());
        set_property(handle, "AVRO_TSF_HIVE", scope.hive());
        ERROR_SUCCESS
    }
}

#[cfg(test)]
mod tests {
    use super::{check_install_dir, Disposition, Session};
    use std::path::Path;

    // Forward slashes: both Windows and unix path parsing split on them, so
    // the same cases exercise the same code on every CI platform (the
    // canonicalize branch never fires for these non-existent paths, which is
    // exactly the fresh-install case).
    fn allowed(install: &str, root: &str) -> bool {
        check_install_dir(Path::new(install), Path::new(root)).is_ok()
    }

    #[test]
    fn accepts_the_normal_layout() {
        assert!(allowed(
            "C:/Program Files/Avro Keyboard",
            "C:/Program Files"
        ));
    }

    #[test]
    fn accepts_a_subfolder_and_a_trailing_separator() {
        assert!(allowed(
            "C:/Program Files/Avro Keyboard/",
            "C:/Program Files"
        ));
        assert!(allowed(
            "C:/Program Files/Avro Keyboard/config",
            "C:/Program Files"
        ));
    }

    #[test]
    fn accepts_case_variants() {
        assert!(allowed(
            "c:/program files/AVRO KEYBOARD",
            "C:/Program Files"
        ));
    }

    #[test]
    fn rejects_the_root_itself() {
        assert!(!allowed("C:/Program Files", "C:/Program Files"));
        assert!(!allowed("C:/Program Files/", "C:/Program Files/"));
    }

    #[test]
    fn rejects_a_sibling_that_shares_the_prefix() {
        // The case a string prefix test gets wrong.
        assert!(!allowed(
            "C:/Program FilesEvil/Avro Keyboard",
            "C:/Program Files"
        ));
    }

    #[test]
    fn rejects_parent_dir_traversal() {
        assert!(!allowed(
            "C:/Program Files/../Users/me/Avro Keyboard",
            "C:/Program Files"
        ));
        assert!(!allowed(
            "C:/Program Files/Avro Keyboard/../../Program FilesEvil",
            "C:/Program Files"
        ));
        assert!(!allowed(
            "C:/Program Files/Avro Keyboard/..",
            "C:/Program Files"
        ));
    }

    #[test]
    fn rejects_another_drive_or_root() {
        assert!(!allowed("D:/Avro Keyboard", "C:/Program Files"));
        assert!(!allowed("C:/Users/me/Avro Keyboard", "C:/Program Files"));
    }

    #[test]
    fn rejects_relative_and_empty_paths() {
        assert!(!allowed("Avro Keyboard", "C:/Program Files"));
        assert!(!allowed("", "C:/Program Files"));
        assert!(!allowed("C:/Program Files/Avro Keyboard", ""));
    }

    /// The entry point must never let an install through when it cannot read
    /// the properties: a null session handle is the cheapest way to prove the
    /// real msi.dll calls are wired and the failure path returns 1603.
    #[cfg(windows)]
    #[test]
    fn entry_point_fails_closed_without_a_session() {
        assert_eq!(super::ca::VerifyInstallDir(0), 1603);
    }

    #[test]
    fn same_install_folder_matches_after_normalizing() {
        let folder = "C:\\Program Files\\Avro Keyboard";
        assert!(super::same_install_folder(folder, folder));
        // Case, trailing separators and surrounding whitespace can differ
        // between the INSTALLFOLDER property and what ARP stored.
        assert!(super::same_install_folder(
            folder,
            "c:\\program files\\avro keyboard\\"
        ));
        assert!(super::same_install_folder(
            "C:\\Program Files\\Avro Keyboard\\",
            " C:\\Program Files\\Avro Keyboard "
        ));
    }

    #[test]
    fn same_install_folder_fails_closed() {
        // An empty InstallLocation is never a match: our own installs always
        // author ARPINSTALLLOCATION, so empty means "unreadable or not ours".
        assert!(!super::same_install_folder(
            "C:\\Program Files\\Avro Keyboard",
            ""
        ));
        assert!(!super::same_install_folder("", ""));
        assert!(!super::same_install_folder(
            "",
            "C:\\Program Files\\Avro Keyboard"
        ));
        // A different folder - or a sibling that shares the prefix - is the
        // spoof this comparison exists to catch.
        assert!(!super::same_install_folder(
            "C:\\Users\\me\\evil",
            "C:\\Program Files\\Avro Keyboard"
        ));
        assert!(!super::same_install_folder(
            "C:\\Program Files\\Avro KeyboardEvil",
            "C:\\Program Files\\Avro Keyboard"
        ));
    }

    /// A session that claims an existing install from `folder`, while the
    /// installed product records `location`.
    fn existing(
        action: &str,
        upgrading: bool,
        installed: bool,
        folder: &str,
        location: &str,
    ) -> Session {
        Session {
            action: action.to_string(),
            upgrading,
            installed,
            install_folder: folder.to_string(),
            install_location: location.to_string(),
            ..Session::default()
        }
    }

    #[test]
    fn a_fresh_install_is_refused() {
        let fresh = Session {
            action: "INSTALL".to_string(),
            ..Session::default()
        };
        assert_eq!(fresh.disposition(), Disposition::Refuse);
    }

    #[test]
    fn an_upgrade_from_the_recorded_folder_is_never_blocked() {
        // Installed is NOT set on a major upgrade (the NEW product code is not
        // installed yet) - UPGRADINGPRODUCTCODE is the discriminator, and the
        // folder is the one the OLD product recorded.
        let upgrade = existing(
            "INSTALL",
            true,
            false,
            "C:\\Program Files\\Avro Keyboard",
            "C:\\Program Files\\Avro Keyboard",
        );
        assert_eq!(upgrade.disposition(), Disposition::ContinueExisting);
    }

    #[test]
    fn an_upgrade_into_another_folder_is_refused() {
        // msiexec /i avro.msi INSTALLFOLDER=C:\Users\me\evil
        //   UPGRADINGPRODUCTCODE={old}
        let spoofed = existing(
            "INSTALL",
            true,
            false,
            "C:\\Users\\me\\evil",
            "C:\\Program Files\\Avro Keyboard",
        );
        assert_eq!(spoofed.disposition(), Disposition::Refuse);
    }

    #[test]
    fn a_spoofed_upgrade_property_is_not_trusted() {
        // msiexec /i avro.msi INSTALLFOLDER=C:\Users\me\evil UPGRADINGPRODUCTCODE={x}
        // on a fresh install: the property is public, so only the machine's
        // product state and the named product's upgrade code make it
        // evidence. MsiQueryProductStateW returns -1 (absent), -2 (unknown)
        // or 0 for a code that is not here.
        for state in [-2, -1, 0] {
            assert!(!super::upgrading_is_real(
                true,
                state,
                super::OUR_UPGRADE_CODE,
                "1"
            ));
        }
        // A real product of OUR family: INSTALLSTATE_DEFAULT (5) or a
        // non-default presence (advertised/broken/local/source = 1..=4).
        for state in [1, 2, 3, 4, 5] {
            assert!(super::upgrading_is_real(
                true,
                state,
                super::OUR_UPGRADE_CODE,
                "1"
            ));
        }
        assert!(
            !super::upgrading_is_real(false, 5, super::OUR_UPGRADE_CODE, "1"),
            "state alone is not a claim"
        );
        // Any installed product's code can be named - an unrelated product's
        // upgrade code must not turn a spoof into an upgrade.
        assert!(
            !super::upgrading_is_real(true, 5, "AAAAAAAA-0000-0000-0000-000000000000", "1"),
            "an unrelated installed product is not our upgrade"
        );
        // Braces and lowercase are how MSI and the registry may hand it over.
        let braced = format!("{{{}}}", super::OUR_UPGRADE_CODE.to_lowercase());
        assert!(super::upgrading_is_real(true, 5, &braced, "1"));
        // A per-user product can carry our UpgradeCode (no elevation needed to
        // install one), so only a per-machine product counts: the installer
        // leaves ALLUSERS empty for a per-user install and "2" is what an
        // author may have written before it was reset.
        for all_users in ["", "2", "0"] {
            assert!(
                !super::upgrading_is_real(true, 5, super::OUR_UPGRADE_CODE, all_users),
                "a per-user product named in UPGRADINGPRODUCTCODE is not our upgrade"
            );
        }
    }

    #[test]
    fn same_upgrade_code_normalizes_braces_and_case() {
        let ours = super::OUR_UPGRADE_CODE;
        assert!(super::same_upgrade_code(ours, ours));
        assert!(super::same_upgrade_code(&format!("{{{ours}}}"), ours));
        assert!(super::same_upgrade_code(&ours.to_lowercase(), ours));
        assert!(super::same_upgrade_code(
            &format!("  {{{}}}  ", ours.to_lowercase()),
            ours
        ));
        // Ours side may be braced too.
        assert!(super::same_upgrade_code(ours, &format!("{{{ours}}}")));
    }

    #[test]
    fn same_upgrade_code_rejects_mismatches_and_empties() {
        let ours = super::OUR_UPGRADE_CODE;
        assert!(!super::same_upgrade_code(
            "AAAAAAAA-0000-0000-0000-000000000000",
            ours
        ));
        assert!(!super::same_upgrade_code("", ours));
        assert!(!super::same_upgrade_code("{}", ours));
        assert!(!super::same_upgrade_code(ours, ""));
        // An unreadable code fails closed even when both sides are empty.
        assert!(!super::same_upgrade_code("", ""));
    }

    #[test]
    fn installed_is_real_needs_a_really_installed_product() {
        assert!(super::installed_is_real(true, 5));
        for state in [-2, -1, 0] {
            assert!(!super::installed_is_real(true, state));
        }
        assert!(
            !super::installed_is_real(false, 5),
            "state alone is not a claim"
        );
    }

    #[test]
    fn upgrade_code_matches_the_wix_source() {
        // OUR_UPGRADE_CODE and the Package in main.wxs must be the same GUID:
        // the MSI's major-upgrade detection matches on it, and the guard
        // trusts a carried product only if its UpgradeCode is this one.
        let wix = include_str!("../wix/main.wxs");
        assert!(
            wix.contains(&format!("UpgradeCode=\"{}\"", super::OUR_UPGRADE_CODE)),
            "main.wxs does not declare UpgradeCode=\"{}\"",
            super::OUR_UPGRADE_CODE
        );
    }

    #[test]
    fn a_spoofed_remove_property_is_ignored_on_a_fresh_install() {
        // ACTION is normally installer-set but can be spoofed (it is a public
        // property); the remove path runs no code out of the folder either
        // way, so it is believed unconditionally.
        assert!(super::remove_is_real("REMOVE", "", false));
        // The REMOVE property is public: on a fresh install it is a spoof.
        assert!(!super::remove_is_real("INSTALL", "ALL", false));
        // The OLD product's removal inside a major upgrade HAS its product
        // installed, so there the property is honoured even if ACTION is not
        // REMOVE in the nested session.
        assert!(super::remove_is_real("INSTALL", "ALL", true));
        assert!(!super::remove_is_real("INSTALL", "", true));
    }

    #[test]
    fn a_repair_or_reinstall_is_never_blocked() {
        // ACTION=REPAIR is folder-checked like any existing install.
        let repair = existing(
            "REPAIR",
            false,
            true,
            "C:\\Program Files\\Avro Keyboard",
            "C:\\Program Files\\Avro Keyboard",
        );
        assert_eq!(repair.disposition(), Disposition::ContinueExisting);
        let reinstall = existing(
            "INSTALL",
            false,
            true,
            "C:\\Program Files\\Avro Keyboard",
            "C:\\Program Files\\Avro Keyboard",
        );
        assert_eq!(reinstall.disposition(), Disposition::ContinueExisting);
    }

    #[test]
    fn a_repair_without_an_installed_product_is_refused() {
        // ACTION is public and command-line settable: ACTION=REPAIR alone is
        // a one-word bypass attempt, but the disposition does not trust it -
        // with nothing installed there is no existing-install branch, so the
        // folder is refused.
        let bare = existing("REPAIR", false, false, "C:\\Users\\me\\evil", "");
        assert_eq!(bare.disposition(), Disposition::Refuse);
        // With the product installed, a repair enters the existing-install
        // branch - and a moved folder is still refused by the folder check.
        let moved = existing(
            "REPAIR",
            false,
            true,
            "C:\\Users\\me\\evil",
            "C:\\Program Files\\Avro Keyboard",
        );
        assert_eq!(moved.disposition(), Disposition::Refuse);
    }

    #[test]
    fn an_uninstall_continues_without_running_code() {
        // ACTION=REMOVE and the REMOVE property are both honoured; the old
        // product's removal inside a major upgrade also carries REMOVE.
        let uninstall = Session {
            action: "REMOVE".to_string(),
            remove: true,
            upgrading: true,
            ..Session::default()
        };
        assert_eq!(uninstall.disposition(), Disposition::ContinueWithoutCode);
        let via_property = Session {
            action: "INSTALL".to_string(),
            remove: true,
            ..Session::default()
        };
        assert_eq!(via_property.disposition(), Disposition::ContinueWithoutCode);
    }

    #[test]
    fn scope_defaults_to_all_users() {
        // Empty is the silent install (no dialog): it must behave exactly like
        // before the choice existed. Unrecognized values stay on the safe,
        // fully-supported side too.
        for raw in ["", " ", "all", "ALL", "all users", "1", "user", "machine"] {
            assert_eq!(
                super::Scope::from_property(raw),
                super::Scope::AllUsers,
                "{raw:?} must not select the user hive"
            );
        }
    }

    #[test]
    fn only_an_explicit_me_selects_the_user_hive() {
        for raw in ["me", "ME", " Me ", "Me"] {
            assert_eq!(super::Scope::from_property(raw), super::Scope::MeOnly);
        }
    }

    #[test]
    fn scope_names_its_hive_and_normalized_property() {
        assert_eq!(super::Scope::AllUsers.hive(), "HKLM");
        assert_eq!(super::Scope::MeOnly.hive(), "HKCU");
        assert_eq!(super::Scope::from_property("all").property(), "all");
        assert_eq!(super::Scope::from_property("me").property(), "me");
        // The CA writes the normalized value back, so a garbage input becomes
        // an explicit all-users property.
        assert_eq!(super::Scope::from_property("garbage").property(), "all");
    }

    #[test]
    fn scope_property_matches_the_wix_source() {
        // The dialog's radio group and the execute-sequence conditions share
        // the property name with this parser; drift would silently leave the
        // choice unread. The default must stay all-users.
        let wix = include_str!("../wix/main.wxs");
        assert!(
            wix.contains("<Property Id=\"AVRO_TSF_SCOPE\" Value=\"all\"/>"),
            "main.wxs does not default AVRO_TSF_SCOPE to all users"
        );
        assert!(
            wix.contains("Property=\"AVRO_TSF_SCOPE\""),
            "main.wxs has no radio group bound to AVRO_TSF_SCOPE"
        );
    }

    #[cfg(windows)]
    #[test]
    fn scope_entry_point_without_a_session_keeps_the_default() {
        // A null session reads as an empty property, which is all-users; the
        // entry point must not fail the install over it.
        assert_eq!(super::ca::SetRegistrationScope(0), 0);
    }
}

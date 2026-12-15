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

#[cfg(windows)]
mod ca {
    use std::path::Path;

    /// `MSIHANDLE` is `unsigned long` in msi.h - 32-bit on every supported
    /// architecture.
    type MsiHandle = u32;

    const ERROR_SUCCESS: u32 = 0;
    const ERROR_MORE_DATA: u32 = 234;
    const ERROR_INSTALL_FAILURE: u32 = 1603;
    const INSTALLMESSAGE_ERROR: u32 = 0x0100_0000;

    // Raw msi.dll imports: the crate is a workspace "portable" member (tested
    // on ubuntu in ci.yml) and a `windows` crate dependency would break that
    // classification for four functions.
    #[link(name = "msi")]
    extern "system" {
        fn MsiGetPropertyW(
            handle: MsiHandle,
            name: *const u16,
            value: *mut u16,
            len: *mut u32,
        ) -> u32;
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

    fn report_error(handle: MsiHandle, message: &str) {
        unsafe {
            let record = MsiCreateRecord(2);
            if record == 0 {
                return;
            }
            let message = wide(message);
            MsiRecordSetStringW(record, 1, message.as_ptr());
            MsiProcessMessage(handle, INSTALLMESSAGE_ERROR, record);
            MsiCloseHandle(record);
        }
    }

    /// Entry point of the `VerifyInstallDir` custom action in main.wxs
    /// (`DllEntry="VerifyInstallDir"`): 0 lets the install continue, 1603
    /// aborts it after the error message has been shown/logged.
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
        let outcome = if install_dir.is_empty() || program_files.is_empty() {
            Err("Avro Keyboard: the install directory could not be resolved - refusing to run the TSF registration. Pass INSTALLFOLDER=<installed folder under Program Files> on the msiexec command line.".to_string())
        } else {
            super::check_install_dir(Path::new(&install_dir), Path::new(&program_files))
        };
        match outcome {
            Ok(()) => ERROR_SUCCESS,
            Err(message) => {
                report_error(handle, &message);
                ERROR_INSTALL_FAILURE
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::check_install_dir;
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
}

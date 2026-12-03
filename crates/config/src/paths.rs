//! Data-file resolution for UI hosts, mirroring `tsf::settings::bundled_*_path`
//! without the tsf dependency: installed layout `<exe-dir>\data\<file>`, dev
//! layout `<exe-dir>\..\..\data\<file>`.

use std::path::{Path, PathBuf};

/// Resolve `file` against an exe directory: the installed layout first,
/// then the dev-tree layout. Returns the path only when the file exists —
/// callers treat `None` as "run without this payload".
pub fn resolve_data_file(exe_dir: &Path, file: &str) -> Option<PathBuf> {
    let installed = exe_dir.join("data").join(file);
    if installed.is_file() {
        return Some(installed);
    }
    let dev = exe_dir.join("..").join("..").join("data").join(file);
    if dev.is_file() {
        return Some(dev);
    }
    None
}

/// Resolve against the CURRENT exe. `None` when the exe path is unknown or
/// the file is absent in both layouts.
pub fn bundled_data_file(file: &str) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    resolve_data_file(dir, file)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_case(with_file: bool) -> (TempDirGuard, PathBuf) {
        let base = std::env::temp_dir().join(format!(
            "avro_paths_test_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let exe_dir = base.join("target").join("debug");
        std::fs::create_dir_all(exe_dir.join("data")).unwrap();
        if with_file {
            std::fs::write(exe_dir.join("data").join("x.dct"), "k v\n").unwrap();
        }
        (TempDirGuard(base.clone()), exe_dir)
    }

    struct TempDirGuard(PathBuf);
    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn installed_layout_wins_when_present() {
        let (_g, exe_dir) = tmp_case(true);
        let got = resolve_data_file(&exe_dir, "x.dct").unwrap();
        assert_eq!(got, exe_dir.join("data").join("x.dct"));
    }

    #[test]
    fn dev_layout_found_two_levels_up() {
        let (_g, exe_dir) = tmp_case(false);
        // data/x.dct lives beside target/, i.e. two levels above target/debug.
        let repo_data = exe_dir.join("..").join("..").join("data");
        std::fs::create_dir_all(&repo_data).unwrap();
        std::fs::write(repo_data.join("x.dct"), "k v\n").unwrap();
        let got = resolve_data_file(&exe_dir, "x.dct").unwrap();
        assert!(got.ends_with(Path::new("data").join("x.dct")));
    }

    #[test]
    fn missing_everywhere_is_none() {
        let (_g, exe_dir) = tmp_case(false);
        assert!(resolve_data_file(&exe_dir, "nope.dct").is_none());
    }
}

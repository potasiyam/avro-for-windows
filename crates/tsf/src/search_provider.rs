//! Search-provider half: `ITfFnSearchCandidateProvider` behind an
//! `ITfFunctionProvider` advised at Activate (`AdviseSingleSink` — no
//! registry entry, no category). Stateless lane: one shared `WordDb`
//! connection per provider handle, cloned (Arc bump) per query — never the
//! live composition engine; logs carry query LENGTH, never content
//! (SampleIME ground truth).

use std::path::PathBuf;

use windows::core::{implement, ComObjectInner, Result, BSTR};
use windows::Win32::Foundation::{E_INVALIDARG, E_NOTIMPL, HWND, S_FALSE};
use windows::Win32::UI::TextServices::{
    IEnumTfCandidates, IEnumTfCandidates_Impl, ITfCandidateList, ITfCandidateList_Impl,
    ITfCandidateString, ITfCandidateString_Impl, ITfFnConfigure, ITfFnConfigure_Impl,
    ITfFnSearchCandidateProvider, ITfFnSearchCandidateProvider_Impl, ITfFnShowHelp,
    ITfFnShowHelp_Impl, ITfFunction_Impl, TfCandidateResult,
};

use avro_keyboard_parser::WordDb;

/// The provider object (created fresh per `GetFunction`; stateless).
#[implement(ITfFnSearchCandidateProvider)]
pub(crate) struct SearchCandidateProvider {
    /// Opened once when the shell first asks for the function; `WordDb::clone`
    /// shares the same (mutex-guarded) SQLite connection across queries — a
    /// perf-only change, since the bundled DB is immutable.
    db: Option<WordDb>,
}

impl SearchCandidateProvider {
    pub(crate) fn new(db_path: Option<PathBuf>) -> Self {
        let db = db_path.and_then(|p| WordDb::open(&p));
        Self { db }
    }

    pub(crate) fn interface(db_path: Option<PathBuf>) -> ITfFnSearchCandidateProvider {
        Self::new(db_path).into_object().to_interface()
    }

    /// The stateless lane: reuse the provider's connection via a cheap Arc
    /// clone, engine candidates through `parser::search_candidates`. Missing
    /// DB / any failure → empty list (a search miss must never error the host).
    fn lane(&self, query: &str) -> Vec<String> {
        match self.db.as_ref() {
            Some(db) => avro_keyboard_parser::search_candidates(query, db.clone()),
            None => Vec::new(),
        }
    }
}

impl ITfFunction_Impl for SearchCandidateProvider_Impl {
    fn GetDisplayName(&self) -> Result<BSTR> {
        Ok(BSTR::from("Avro Keyboard search"))
    }
}

/// ShowHelp half: the shell probes `GUID_NULL + IID_ITfFnShowHelp` before
/// (or instead of) the search pair; answering with S_OK keeps the
/// integration walk alive. Help surface = the config GUI. Best-effort
/// spawn, never blocks the caller.
#[implement(ITfFnShowHelp)]
pub(crate) struct ShowHelp;

impl ITfFunction_Impl for ShowHelp_Impl {
    fn GetDisplayName(&self) -> Result<BSTR> {
        Ok(BSTR::from("Avro Keyboard help"))
    }
}

/// Dev-tree location of the settings app's build output, relative to the repo
/// root (rename-drift tripwired by `dev_settings_exe_path_matches_the_winui_project_layout`).
const DEV_SETTINGS_EXE: &str =
    "crates/config-winui/bin/Debug/net10.0-windows10.0.19041.0/win-x64/AvroKeyboardConfig.exe";

/// Locate the WinUI settings app for a DLL living in `base`. Mirrors the
/// host's `find_settings_exe_from` (kept self-contained — no cross-crate
/// dep). Order is load-bearing: the #156 review found the untested shipped-
/// over-sibling precedence was the root cause of mislaunches.
///   1. `base\config\AvroKeyboardConfig.exe` — shipped MSI layout
///      (`ConfigAppComponents` under `CONFIGFOLDER`), checked first so the
///      real install wins over stale/dev artifacts.
///   2. bounded dev-tree walk (8 levels) — dev builds; stops at the first
///      checkout root so a worktree never picks up another checkout's app.
///   3. `base\AvroKeyboardConfig.exe` — legacy direct sibling (pre-`f17da31`
///      MSI layout and prospective `#148` INSTALLFOLDER layout), kept last
///      because stale siblings beside a dev DLL also match this path.
fn find_settings_exe_from(base: &std::path::Path) -> Option<PathBuf> {
    let shipped = base.join("config").join("AvroKeyboardConfig.exe");
    if shipped.is_file() {
        return Some(shipped);
    }
    let mut dir = base.to_path_buf();
    for _ in 0..8 {
        let Some(parent) = dir.parent() else { break };
        dir = parent.to_path_buf();
        let dev = dir.join(DEV_SETTINGS_EXE);
        if dev.is_file() {
            return Some(dev);
        }
        if dir.join("crates").join("config-winui").is_dir() {
            break;
        }
    }
    let sibling = base.join("AvroKeyboardConfig.exe");
    if sibling.is_file() {
        return Some(sibling);
    }
    None
}

/// Launch hook for the resolved settings exe. Production spawns via
/// CreateProcess; tests install a recorder through [`test_seam`] so `Show`
/// runs hermetically (never a real process launch from the harness).
/// Test-only type: the seams that consume it are `#[cfg(test)]` items.
#[cfg(test)]
type SettingsSpawnFn = fn(&std::path::Path) -> std::io::Result<()>;

fn spawn_settings_process(path: &std::path::Path) -> std::io::Result<()> {
    std::process::Command::new(path).spawn().map(|_| ())
}

/// Test-only seams: resolution-base override + spawn recorder. Both default
/// to "no seam" (production behavior); [`test_seam::install`] pins them for
/// one test scope and the guard restores them on drop.
#[cfg(test)]
static SETTINGS_SEAM_BASE: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);
#[cfg(test)]
static SETTINGS_SEAM_SPAWN: std::sync::Mutex<Option<SettingsSpawnFn>> = std::sync::Mutex::new(None);

/// Directory the settings-exe resolution walks from. Production: the DLL's
/// own folder; tests: the [`test_seam`] override (a hermetic temp layout
/// instead of wherever the test binary happens to live).
fn settings_exe_base() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(base) = SETTINGS_SEAM_BASE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
    {
        return Some(base);
    }
    crate::settings::this_dll_dir()
}

/// Route the launch through the recorder seam when one is installed.
fn launch_settings_exe(path: &std::path::Path) -> std::io::Result<()> {
    #[cfg(test)]
    if let Some(spawn) = *SETTINGS_SEAM_SPAWN
        .lock()
        .unwrap_or_else(|e| e.into_inner())
    {
        return spawn(path);
    }
    spawn_settings_process(path)
}

/// Resolve the settings exe (shipped-first, host-mirrored order — see
/// [`find_settings_exe_from`]) and best-effort launch it. THE one spawn
/// chain for the settings GUI: `ITfFnShowHelp::Show` and `ITfFnConfigure::Show`
/// both land here (#174) — the host Options menu must never grow a second
/// resolution path. Returns the launched path; `None` = exe not found or
/// spawn failed (both only log — a UI affordance must never error the host).
pub(crate) fn open_settings_exe() -> Option<PathBuf> {
    let base = settings_exe_base()?;
    let path = find_settings_exe_from(&base)?;
    match launch_settings_exe(&path) {
        Ok(()) => Some(path),
        Err(e) => {
            crate::alog!("provider: settings exe spawn failed: {e}");
            None
        }
    }
}

/// Installer for the [`SETTINGS_SEAM_BASE`]/[`SETTINGS_SEAM_SPAWN`] seams:
/// pins a hermetic resolution base + spawn recorder for one test scope.
/// The guard restores both on drop — cargo test runs tests on shared
/// threads, and a leaked seam would redirect other tests' launches.
#[cfg(test)]
pub(crate) mod test_seam {
    use std::path::PathBuf;

    /// Scope guard; restores both seams on drop.
    pub(crate) struct SettingsSeamGuard {
        _priv: (),
    }

    impl Drop for SettingsSeamGuard {
        fn drop(&mut self) {
            *super::SETTINGS_SEAM_BASE
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = None;
            *super::SETTINGS_SEAM_SPAWN
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = None;
        }
    }

    pub(crate) fn install(base: PathBuf, spawn: super::SettingsSpawnFn) -> SettingsSeamGuard {
        *super::SETTINGS_SEAM_BASE
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(base);
        *super::SETTINGS_SEAM_SPAWN
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(spawn);
        SettingsSeamGuard { _priv: () }
    }
}

impl ITfFnShowHelp_Impl for ShowHelp_Impl {
    fn Show(&self, _hwndparent: HWND) -> Result<()> {
        crate::alog!("provider: ShowHelp invoked - opening config GUI");
        // Resolve the same shipped-first order the host uses; the DLL lives
        // in INSTALLFOLDER, so `config\` sits beside it on a clean install.
        // Best-effort spawn: failure only logs, never blocks the caller.
        open_settings_exe();
        Ok(())
    }
}

/// ITfFnConfigure half (#174): hosts' "Options…" menus (TSF function
/// catalog, `ctffunc.h`) ask the provider for `GUID_NULL +
/// IID_ITfFnConfigure`, then call `Show` — the configure surface IS the
/// settings app, launched through the same resolution + spawn chain as
/// ShowHelp ([`open_settings_exe`]; one chain, two TSF entry points).
#[implement(ITfFnConfigure)]
pub(crate) struct FnConfigure;

impl ITfFunction_Impl for FnConfigure_Impl {
    fn GetDisplayName(&self) -> Result<BSTR> {
        Ok(BSTR::from("Avro Keyboard Settings"))
    }
}

impl ITfFnConfigure_Impl for FnConfigure_Impl {
    fn Show(
        &self,
        _hwndparent: HWND,
        _langid: u16,
        _rguidprofile: *const windows::core::GUID,
    ) -> Result<()> {
        crate::alog!("provider: FnConfigure Show - opening settings");
        // Same best-effort contract as ShowHelp: a missing exe logs and
        // returns cleanly — an Options-menu click must never error the host.
        open_settings_exe();
        Ok(())
    }
}

impl ITfFnSearchCandidateProvider_Impl for SearchCandidateProvider_Impl {
    fn GetSearchCandidates(
        &self,
        bstrquery: &BSTR,
        _bstrapplicationid: &BSTR,
    ) -> Result<ITfCandidateList> {
        let query = bstrquery.to_string();
        let candidates = self.lane(&query);
        crate::alog!(
            "provider: GetSearchCandidates len={} -> {} candidates",
            query.chars().count(),
            candidates.len()
        );
        Ok(CandidateList::interface(candidates))
    }

    fn SetResult(
        &self,
        bstrquery: &BSTR,
        _bstrapplicationid: &BSTR,
        _bstrresult: &BSTR,
    ) -> Result<()> {
        // No learning (SampleIME precedent); logged by length only.
        crate::alog!("provider: SetResult len={} (ignored)", bstrquery.len());
        Err(windows::core::Error::from_hresult(E_NOTIMPL))
    }
}

/// Immutable snapshot list. Owns its strings; valid after the service
/// deactivates (owltype ownership rule).
#[implement(ITfCandidateList)]
pub(crate) struct CandidateList {
    items: Vec<String>,
}

impl CandidateList {
    pub(crate) fn interface(items: Vec<String>) -> ITfCandidateList {
        Self { items }.into_object().to_interface()
    }
}

impl ITfCandidateList_Impl for CandidateList_Impl {
    fn GetCandidateNum(&self) -> Result<u32> {
        Ok(self.items.len() as u32)
    }

    fn GetCandidate(&self, nindex: u32) -> Result<ITfCandidateString> {
        let Some(text) = self.items.get(nindex as usize) else {
            return Err(E_INVALIDARG.into());
        };
        Ok(CandidateString::interface(nindex, text.clone()))
    }

    fn EnumCandidates(&self) -> Result<IEnumTfCandidates> {
        Ok(CandidateEnum::interface(self.items.clone()))
    }

    fn SetResult(&self, _nindex: u32, _imcr: TfCandidateResult) -> Result<()> {
        Err(windows::core::Error::from_hresult(E_NOTIMPL))
    }
}

/// Snapshot enumerator (same S_FALSE contract as `DisplayAttributeEnum`).
#[implement(IEnumTfCandidates)]
pub(crate) struct CandidateEnum {
    items: Vec<String>,
    pos: std::cell::Cell<usize>,
}

impl CandidateEnum {
    pub(crate) fn interface(items: Vec<String>) -> IEnumTfCandidates {
        Self {
            items,
            pos: std::cell::Cell::new(0),
        }
        .into_object()
        .to_interface()
    }
}

impl IEnumTfCandidates_Impl for CandidateEnum_Impl {
    fn Clone(&self) -> Result<IEnumTfCandidates> {
        // COM Clone preserves the enumeration position.
        let e = CandidateEnum {
            items: self.items.clone(),
            pos: std::cell::Cell::new(self.pos.get()),
        };
        Ok(e.into_object().to_interface())
    }

    fn Next(
        &self,
        ulcount: u32,
        ppcand: *mut Option<ITfCandidateString>,
        pcfetched: *mut u32,
    ) -> Result<()> {
        if ppcand.is_null() {
            return Err(E_INVALIDARG.into());
        }
        let mut fetched = 0u32;
        // SAFETY: writes are bounded by ulcount (the caller's array length) and the pointer was null-checked above (COM enumerator contract).
        unsafe {
            while fetched < ulcount && self.pos.get() < self.items.len() {
                let i = self.pos.get();
                *ppcand.add(fetched as usize) =
                    Some(CandidateString::interface(i as u32, self.items[i].clone()));
                self.pos.set(i + 1);
                fetched += 1;
            }
            if !pcfetched.is_null() {
                *pcfetched = fetched;
            }
        }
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
        let old = self.pos.get();
        let target = old.saturating_add(ulcount as usize);
        self.pos.set(target.min(self.items.len()));
        if target <= self.items.len() {
            Ok(())
        } else {
            Err(S_FALSE.into())
        }
    }
}

#[implement(ITfCandidateString)]
pub(crate) struct CandidateString {
    index: u32,
    text: String,
}

impl CandidateString {
    pub(crate) fn interface(index: u32, text: String) -> ITfCandidateString {
        Self { index, text }.into_object().to_interface()
    }
}

impl ITfCandidateString_Impl for CandidateString_Impl {
    fn GetString(&self) -> Result<BSTR> {
        Ok(BSTR::from(self.text.as_str()))
    }

    fn GetIndex(&self) -> Result<u32> {
        Ok(self.index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::Interface;
    use windows::Win32::UI::TextServices::ITfFunction;

    /// Hermetic temp DB (same seeding discipline as the parser tests:
    /// values the real Database.db3 returns for the same inputs).
    fn temp_db_path(tables: &[(&str, &[&str])]) -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "avro_provider_test_{}_{}.db3",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_file(&path);
        let conn = rusqlite::Connection::open(&path).unwrap();
        for (table, words) in tables {
            conn.execute_batch(&format!("CREATE TABLE \"{table}\" (Words TEXT);"))
                .unwrap();
            for w in *words {
                conn.execute(
                    &format!("INSERT INTO \"{table}\" (Words) VALUES (?1)"),
                    rusqlite::params![w],
                )
                .unwrap();
            }
        }
        drop(conn);
        path
    }

    #[test]
    fn candidate_list_enumerates_and_rejects_oob() {
        let list: ITfCandidateList =
            CandidateList::interface(vec!["আ".to_string(), "আমি".to_string()]);
        unsafe {
            assert_eq!(list.GetCandidateNum().unwrap(), 2);
            let c0 = list.GetCandidate(0).unwrap();
            assert_eq!(c0.GetString().unwrap(), "আ");
            assert_eq!(c0.GetIndex().unwrap(), 0);
            let c1 = list.GetCandidate(1).unwrap();
            assert_eq!(c1.GetString().unwrap(), "আমি");
            assert_eq!(c1.GetIndex().unwrap(), 1);
            assert!(list.GetCandidate(2).is_err(), "OOB must fail, not panic");
            assert_eq!(
                list.SetResult(0, TfCandidateResult(0)).unwrap_err().code(),
                E_NOTIMPL,
                "no learning"
            );
        }
    }

    #[test]
    fn provider_serves_engine_candidates_through_com() {
        let path = temp_db_path(&[("A", &["আমি"])]);
        let provider = SearchCandidateProvider::interface(Some(path));
        unsafe {
            // Full-stack through the COM surface: "ami" → [আমি].
            let list = provider
                .GetSearchCandidates(&BSTR::from("ami"), &BSTR::new())
                .unwrap();
            assert_eq!(list.GetCandidateNum().unwrap(), 1);
            assert_eq!(list.GetCandidate(0).unwrap().GetString().unwrap(), "আমি");
            // Charset-gated query → empty list, never an error.
            let empty = provider
                .GetSearchCandidates(&BSTR::from("ami!"), &BSTR::new())
                .unwrap();
            assert_eq!(empty.GetCandidateNum().unwrap(), 0);
        }
    }

    #[test]
    fn candidate_enum_clone_preserves_position() {
        // COM Clone must continue from the current position, not restart
        // at 0.
        let e = CandidateEnum::interface(vec!["a".to_string(), "b".to_string(), "c".to_string()]);
        unsafe {
            let mut out = [None];
            let mut fetched = 0u32;
            e.Next(&mut out, &mut fetched).unwrap();
            assert_eq!(fetched, 1);
            let c2 = e.Clone().unwrap();
            let mut out2 = [None, None];
            let mut fetched2 = 0u32;
            c2.Next(&mut out2, &mut fetched2).unwrap();
            assert_eq!(fetched2, 2);
            assert_eq!(out2[0].as_ref().unwrap().GetString().unwrap(), "b");
            assert_eq!(out2[1].as_ref().unwrap().GetString().unwrap(), "c");
        }
    }

    #[test]
    fn provider_display_name_and_set_result_contract() {
        let provider = SearchCandidateProvider::interface(None);
        unsafe {
            let f: ITfFunction = provider.cast().expect("ITfFunction base must QI");
            assert_eq!(f.GetDisplayName().unwrap(), "Avro Keyboard search");
            assert_eq!(
                provider
                    .SetResult(&BSTR::from("ami"), &BSTR::new(), &BSTR::from("আমি"))
                    .unwrap_err()
                    .code(),
                E_NOTIMPL
            );
        }
    }
}

#[cfg(test)]
mod settings_resolution_tests {
    use super::*;

    /// Unique throwaway root; each test builds a fake install/dev layout in it
    /// (no tempfile dev-dependency — manual setup/teardown, as in the host).
    fn temp_root(tag: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|t| t.as_nanos())
            .unwrap_or(0);
        let d = std::env::temp_dir().join(format!(
            "avro-tsf-find-settings-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&d).expect("create temp root");
        d
    }

    fn write_stub(path: &std::path::Path) {
        std::fs::create_dir_all(path.parent().expect("stub has a parent"))
            .expect("create stub dirs");
        std::fs::write(path, b"stub").expect("write stub");
    }

    /// Rename-drift tripwire: the dev-tree walk hardcodes the settings app's
    /// project-relative build path; fail at `cargo test` time if it moves.
    #[test]
    fn dev_settings_exe_path_matches_the_winui_project_layout() {
        assert!(
            DEV_SETTINGS_EXE.starts_with("crates/config-winui/"),
            "settings-app dir moved again: {DEV_SETTINGS_EXE}"
        );
        assert!(
            DEV_SETTINGS_EXE.ends_with("/AvroKeyboardConfig.exe"),
            "settings exe renamed: {DEV_SETTINGS_EXE}"
        );
    }

    /// THE regression (#160 / #156 review): shipped `config\` must win even
    /// when a real dev-tree app AND a stale direct sibling both exist.
    /// Reordering the shipped check past either would make this fail.
    #[test]
    fn shipped_config_beats_sibling_and_dev_tree() {
        let root = temp_root("precedence");
        let repo = root.join("repo");
        let dll_dir = repo.join("target").join("debug");
        let shipped = dll_dir.join("config").join("AvroKeyboardConfig.exe");
        let sibling = dll_dir.join("AvroKeyboardConfig.exe");
        let dev = repo.join(DEV_SETTINGS_EXE);
        write_stub(&shipped);
        write_stub(&sibling); // stale relic beside the DLL
        write_stub(&dev); // real WinUI app in the dev tree
        let found = find_settings_exe_from(&dll_dir).expect("app found");
        assert_eq!(
            found, shipped,
            "shipped config\\ must win over dev tree and sibling"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Current shipped layout (MSI `ConfigAppComponents` → `CONFIGFOLDER`):
    /// exe is under `config\`, not beside the DLL. No dev tree up the chain
    /// → shipped candidate answers.
    #[test]
    fn shipped_config_layout_resolves_first() {
        let root = temp_root("installed");
        let dll_dir = root.join("Program Files").join("Avro Keyboard");
        let shipped = dll_dir.join("config").join("AvroKeyboardConfig.exe");
        write_stub(&shipped);
        let found = find_settings_exe_from(&dll_dir).expect("app found");
        assert_eq!(found, shipped);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Prospective/pro legacy layout (pre-`f17da31` MSI, draft `#148`): the
    /// exe sits directly beside the DLL with no `config\` subfolder. The
    /// direct sibling is the final fallback when no shipped exe exists.
    #[test]
    fn sibling_layout_resolves_when_config_absent() {
        let root = temp_root("sibling");
        let dll_dir = root.join("bin");
        let sibling = dll_dir.join("AvroKeyboardConfig.exe");
        write_stub(&sibling);
        let found = find_settings_exe_from(&dll_dir).expect("app found");
        assert_eq!(found, sibling);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A stale sibling relic must not shadow the WinUI app the walk finds.
    #[test]
    fn stale_sibling_never_shadows_the_dev_tree_app() {
        let root = temp_root("dev-first");
        let repo = root.join("repo");
        let dll_dir = repo.join("target").join("debug");
        write_stub(&dll_dir.join("AvroKeyboardConfig.exe")); // stale relic
        let dev = repo.join(DEV_SETTINGS_EXE);
        write_stub(&dev); // real WinUI app
        let found = find_settings_exe_from(&dll_dir).expect("app found");
        assert_eq!(found, dev, "stale sibling shadowed the WinUI app");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Neither shipped exe, sibling, nor dev tree → None (ShowHelp no-op).
    #[test]
    fn missing_everywhere_is_none() {
        let root = temp_root("none");
        let dll_dir = root.join("bin");
        std::fs::create_dir_all(&dll_dir).expect("create dll dir");
        assert!(find_settings_exe_from(&dll_dir).is_none());
        let _ = std::fs::remove_dir_all(&root);
    }
}

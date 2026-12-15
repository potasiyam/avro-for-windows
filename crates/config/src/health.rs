//! Home-page health card: one probe per install layer, each with an
//! in-process repair where one exists unelevated. Registration repairs copy
//! the exact elevated `regsvr32` command to the clipboard (spawning
//! elevation from this exe is auto-dismissed). Probes run at launch and on
//! demand, never per frame.

use windows_registry::{CURRENT_USER, LOCAL_MACHINE};

use crate::input_list;
use crate::lang::Lang;

/// One health-check row: pass/fail, human detail, and the repair (if any).
/// Cloned per render loop iteration so repair handlers can re-probe.
#[derive(Clone)]
pub struct Row {
    pub name: &'static str,
    pub ok: bool,
    pub detail: String,
    pub repair: Repair,
}

/// The health rows' display strings, per UI language (En/Bn). One struct so
/// the row builders below stay shape-identical across languages.
struct Text {
    registration: &'static str,
    input_list: &'static str,
    active_input: &'static str,
    dictionary: &'static str,
    user_dict: &'static str,
    reg_ok_fmt: &'static str,
    reg_missing_fmt: &'static str,
    reg_none: &'static str,
    reg_hive_machine: &'static str,
    reg_hive_user: &'static str,
    list_ok: &'static str,
    list_missing: &'static str,
    active_ok: &'static str,
    active_other: &'static str,
    active_unknown: &'static str,
    dict_missing: &'static str,
    ud_none: &'static str,
    ud_entries_suffix: &'static str,
    ud_unreadable: &'static str,
}

impl Text {
    fn of(lang: Lang) -> Self {
        match lang {
            Lang::En => Self {
                registration: "Registration",
                input_list: "Input list",
                active_input: "Active input",
                dictionary: "Dictionary",
                user_dict: "User dictionary",
                reg_ok_fmt: "TIP registered ({0}): {1}",
                reg_missing_fmt: "Registered DLL is missing ({0}): {1}. Reinstall or re-register.",
                reg_none: "TIP is not registered (HKLM or HKCU).",
                reg_hive_machine: "per-machine HKLM",
                reg_hive_user: "per-user HKCU",
                list_ok: "Keyboard is in your Win+Space list.",
                list_missing: "Keyboard is missing from Win+Space.",
                active_ok: "Avro is the active input.",
                active_other: "Another input is active.",
                active_unknown: "Cannot read session input.",
                dict_missing: "No database. Dictionary is off. Typing is char-only.",
                ud_none: "No user.dict yet. It is created on Save.",
                ud_entries_suffix: " entries",
                ud_unreadable: "unreadable",
            },
            Lang::Bn => Self {
                registration: "রেজিস্ট্রেশন",
                input_list: "ইনপুট তালিকা",
                active_input: "সক্রিয় ইনপুট",
                dictionary: "অভিধান",
                user_dict: "ইউজার অভিধান",
                reg_ok_fmt: "TIP নিবন্ধিত ({0}): {1}",
                reg_missing_fmt:
                    "নিবন্ধিত DLL ডিস্কে নেই ({0}): {1}। MSI মেরামত করুন বা আবার রেজিস্টার করুন।",
                reg_none: "TIP নিবন্ধিত নয় (HKLM বা HKCU)।",
                reg_hive_machine: "সবার জন্য HKLM",
                reg_hive_user: "শুধু এই ব্যবহারকারী HKCU",
                list_ok: "কীবোর্ডটি আপনার Win+Space তালিকায় আছে।",
                list_missing: "কীবোর্ডটি Win+Space তালিকায় নেই (প্রতি-ব্যবহারকারী)।",
                active_ok: "এই সেশনে Avro-ই সক্রিয় ইনপুট।",
                active_other: "অন্য একটি ইনপুট সক্রিয় — টাইপিং যাচ্ছে অন্য কীবোর্ডে।",
                active_unknown: "এই মুহূর্তে সেশনের ইনপুট অবস্থা পড়া যাচ্ছে না।",
                dict_missing: "Database.db3 পাওয়া যায়নি (বা 0-বাইট ফাইল) — অভিধান নিষ্ক্রিয়, \
                 টাইপিং char-only থাকবে।",
                ud_none: "এখনো user.dict নেই — প্রথম সেভে তৈরি হবে।",
                ud_entries_suffix: "টি শব্দ",
                ud_unreadable: "পড়া যাচ্ছে না",
            },
        }
    }
}

/// What the row's repair button does. `Elevated` copies a command.
#[derive(Clone)]
pub enum Repair {
    None,
    /// Per-user input-list heal (`input.dll!InstallLayoutOrTip`).
    EnsureEnabled,
    /// Activate the Avro profile for this session.
    SwitchToBangla,
    /// Copy an elevated command for the user to paste into an admin console.
    Elevated(String),
}

/// TIP CLSID (mirrors tsf `registration.rs`; config has no tsf dependency).
const CLSID: &str = "{48e0917f-240b-4786-b6df-9c20736e73e8}";

/// Probe every layer, in install order. Cheap (a handful of registry reads
/// plus file stats); called at launch and on explicit re-runs only. Row names
/// and details render in the chosen UI language (paths and command text
/// stay as-is).
pub fn probe(lang: Lang) -> Vec<Row> {
    let x = Text::of(lang);
    let reg = tip_registration();
    let dll = reg.as_ref().map(|(_, p)| p.as_path());
    vec![
        registration_row(&x, reg.as_ref().map(|(h, p)| (*h, p.as_path()))),
        input_list_row(&x),
        session_row(&x),
        dictionary_row(&x, dll),
        user_dict_row(&x, lang),
    ]
}

/// Registry hive a COM CLSID registration was found in. The TSF profile stays
/// machine-wide (HKLM CTF\TIP); only the CLSID/InprocServer32 entry can also be
/// per-user (HKCU\Software\Classes) for an unelevated install.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Hive {
    /// `HKLM\Software\Classes` — the MSI / elevated install.
    Machine,
    /// `HKCU\Software\Classes` — per-user install.
    User,
}

/// Read-order resolution for the CLSID `InprocServer32` default value: HKLM
/// first, HKCU as the fallback. Pure so the order is unit-testable without a
/// registry.
///
/// HKLM wins deliberately: it is the install-wide registration the TSF profile
/// lives beside. COM itself resolves the merged HKCR view with HKCU *ahead* of
/// HKLM, so a leftover per-user entry would win at activation even though this
/// probe reports HKLM — `DllRegisterServer` removes that stale leftover when it
/// writes HKLM (crates/tsf/src/registration.rs).
pub(crate) fn resolve_registration(
    machine: Option<std::path::PathBuf>,
    user: Option<std::path::PathBuf>,
) -> Option<(Hive, std::path::PathBuf)> {
    machine
        .map(|p| (Hive::Machine, p))
        .or_else(|| user.map(|p| (Hive::User, p)))
}

/// The CLSID `InprocServer32` default value from one hive, if present.
fn inproc_server_path(root: &windows_registry::Key) -> Option<std::path::PathBuf> {
    let key = root
        .open(format!("SOFTWARE\\Classes\\CLSID\\{CLSID}\\InprocServer32"))
        .ok()?;
    let value = key.get_string("").ok()?;
    Some(std::path::PathBuf::from(value))
}

/// The registered DLL and the hive it came from (HKLM first, then HKCU).
pub(crate) fn tip_registration() -> Option<(Hive, std::path::PathBuf)> {
    resolve_registration(
        inproc_server_path(LOCAL_MACHINE),
        inproc_server_path(CURRENT_USER),
    )
}

/// The registered DLL path, whichever hive holds it.
pub fn tip_dll_path() -> Option<std::path::PathBuf> {
    tip_registration().map(|(_, path)| path)
}

/// The TIP DLL resolved from `dir`: beside the exe in the dev tree, one
/// directory up in the installed layout (the settings exe lives in
/// `INSTALLFOLDER\config`, `AvroKeyboard.dll` in `INSTALLFOLDER`). Falls back
/// to the beside-exe path when neither exists, so the command names a file.
fn dll_in_or_above(dir: &std::path::Path) -> std::path::PathBuf {
    let beside = dir.join("AvroKeyboard.dll");
    if beside.is_file() {
        return beside;
    }
    if let Some(parent) = dir.parent() {
        let up = parent.join("AvroKeyboard.dll");
        if up.is_file() {
            return up;
        }
    }
    beside
}

fn sibling_dll_path() -> std::path::PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(dll_in_or_above))
        .unwrap_or_else(|| std::path::PathBuf::from("AvroKeyboard.dll"))
}

fn registration_row(x: &Text, registered: Option<(Hive, &std::path::Path)>) -> Row {
    let hive_label = |hive: Hive| match hive {
        Hive::Machine => x.reg_hive_machine,
        Hive::User => x.reg_hive_user,
    };
    match registered {
        Some((hive, path)) if path.is_file() => Row {
            name: x.registration,
            ok: true,
            detail: x
                .reg_ok_fmt
                .replace("{0}", hive_label(hive))
                .replace("{1}", &path.display().to_string()),
            repair: Repair::None,
        },
        Some((hive, path)) => Row {
            name: x.registration,
            ok: false,
            detail: x
                .reg_missing_fmt
                .replace("{0}", hive_label(hive))
                .replace("{1}", &path.display().to_string()),
            repair: Repair::Elevated(format!("regsvr32 \"{}\"", sibling_dll_path().display())),
        },
        None => Row {
            name: x.registration,
            ok: false,
            detail: x.reg_none.to_string(),
            repair: Repair::Elevated(format!("regsvr32 \"{}\"", sibling_dll_path().display())),
        },
    }
}

fn input_list_row(x: &Text) -> Row {
    if input_list::tip_enabled_for_user() {
        Row {
            name: x.input_list,
            ok: true,
            detail: x.list_ok.to_string(),
            repair: Repair::None,
        }
    } else {
        Row {
            name: x.input_list,
            ok: false,
            detail: x.list_missing.to_string(),
            repair: Repair::EnsureEnabled,
        }
    }
}

/// Snapshot, deliberately NOT live: computed at probe time only — the tray
/// badge is the real-time indicator (foreground HKL). Do not add polling here.
fn session_row(x: &Text) -> Row {
    match input_list::active_tip_is_avro() {
        Some(true) => Row {
            name: x.active_input,
            ok: true,
            detail: x.active_ok.to_string(),
            repair: Repair::None,
        },
        Some(false) => Row {
            name: x.active_input,
            ok: false,
            detail: x.active_other.to_string(),
            repair: Repair::SwitchToBangla,
        },
        None => Row {
            name: x.active_input,
            ok: false,
            detail: x.active_unknown.to_string(),
            repair: Repair::SwitchToBangla,
        },
    }
}

/// Mirrors tsf `bundled_database_path`: `<dll_dir>\data\Database.db3`
/// (installed layout) or `<repo>\data\Database.db3` (dev tree). A zero-byte
/// file is the gitignored placeholder — a failure for this row, not a pass.
fn dictionary_row(x: &Text, registered: Option<&std::path::Path>) -> Row {
    let base = registered
        .map(|p| p.to_path_buf())
        .unwrap_or_else(sibling_dll_path);
    for candidate in dictionary_candidates(&base) {
        if let Ok(meta) = std::fs::metadata(&candidate) {
            if meta.is_file() && meta.len() > 0 {
                return Row {
                    name: x.dictionary,
                    ok: true,
                    detail: format!("{} ({} KB)", candidate.display(), meta.len() / 1024),
                    repair: Repair::None,
                };
            }
        }
    }
    Row {
        name: x.dictionary,
        ok: false,
        detail: x.dict_missing.to_string(),
        repair: Repair::None,
    }
}

/// Where `Database.db3` may live, given the DLL file path: `data\` beside
/// the DLL (installed layout) or `<repo>\data\` (dev tree — THREE parents
/// from the file: debug → target → repo root).
fn dictionary_candidates(base: &std::path::Path) -> Vec<std::path::PathBuf> {
    let installed = base.parent().map(|d| d.join("data\\Database.db3"));
    let dev = base
        .parent()
        .and_then(|d| d.parent())
        .and_then(|d| d.parent())
        .map(|d| d.join("data\\Database.db3"));
    [installed, dev].into_iter().flatten().collect()
}

fn user_dict_row(x: &Text, lang: Lang) -> Row {
    let path = crate::user_dict::user_dict_path();
    if !path.exists() {
        return Row {
            name: x.user_dict,
            ok: true,
            detail: x.ud_none.to_string(),
            repair: Repair::None,
        };
    }
    match std::fs::read_to_string(&path) {
        Ok(content) => Row {
            name: x.user_dict,
            ok: true,
            detail: format!(
                "{}, {}{}",
                path.display(),
                lang.digits(
                    &crate::user_dict::UserDict::parse(&content)
                        .len()
                        .to_string()
                ),
                x.ud_entries_suffix
            ),
            repair: Repair::None,
        },
        Err(e) => Row {
            name: x.user_dict,
            ok: false,
            detail: format!("{} {}: {e}", path.display(), x.ud_unreadable),
            repair: Repair::None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The repair target must exist in BOTH layouts: beside the exe (dev tree)
    /// or one directory up (installed: exe in `config\`, DLL in the parent).
    #[test]
    fn dll_in_or_above_prefers_beside_then_parent() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("avro_repair_{}_{stamp}", std::process::id()));
        let config = root.join("config");
        std::fs::create_dir_all(&config).unwrap();

        // Neither exists: the beside-exe path is returned.
        assert_eq!(dll_in_or_above(&config), config.join("AvroKeyboard.dll"));

        // Installed layout: only the parent holds the DLL.
        std::fs::write(root.join("AvroKeyboard.dll"), b"x").unwrap();
        assert_eq!(dll_in_or_above(&config), root.join("AvroKeyboard.dll"));

        // Dev layout: the sibling wins over the parent.
        std::fs::write(config.join("AvroKeyboard.dll"), b"x").unwrap();
        assert_eq!(dll_in_or_above(&config), config.join("AvroKeyboard.dll"));

        std::fs::remove_dir_all(&root).unwrap();
    }

    /// The dictionary probe follows the REGISTERED DLL's directory, whichever
    /// hive registered it: an HKCU-only install must read its own `data\`,
    /// not the dev tree beside this exe. (The resolution order stays HKLM
    /// first; this pins what the row does with the path it is handed.)
    #[test]
    fn dictionary_row_probes_beside_the_registered_dll() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("avro_dict_{}_{stamp}", std::process::id()));
        let data = root.join("data");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(data.join("Database.db3"), b"x").unwrap();

        let row = dictionary_row(&Text::of(Lang::En), Some(&root.join("AvroKeyboard.dll")));
        assert!(row.ok, "{}", row.detail);
        assert!(row
            .detail
            .contains(&data.join("Database.db3").display().to_string()));

        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Read order is HKLM first, HKCU fallback: a per-user install is still
    /// reported (not "not registered"), and a machine-wide one wins when both
    /// exist.
    #[test]
    fn registration_resolution_prefers_hklm_then_hkcu() {
        let machine = std::path::PathBuf::from("C:\\Program Files\\Avro\\AvroKeyboard.dll");
        let user = std::path::PathBuf::from("C:\\Users\\u\\Avro\\AvroKeyboard.dll");

        assert_eq!(
            resolve_registration(Some(machine.clone()), Some(user.clone())),
            Some((Hive::Machine, machine.clone()))
        );
        assert_eq!(
            resolve_registration(None, Some(user.clone())),
            Some((Hive::User, user))
        );
        assert_eq!(
            resolve_registration(Some(machine.clone()), None),
            Some((Hive::Machine, machine))
        );
        assert_eq!(resolve_registration(None, None), None);
    }

    /// The row names the hive the registration came from, and keeps the
    /// elevated repair away from a valid per-user registration.
    #[test]
    fn registration_row_reports_the_hive() {
        let dir = std::env::temp_dir().join(format!("avro_reg_hive_{}", std::process::id()));
        std::fs::create_dir_all(&dir).ok();
        let dll = dir.join("AvroKeyboard.dll");
        std::fs::write(&dll, b"x").ok();

        let x = Text::of(Lang::En);
        let row = registration_row(&x, Some((Hive::User, &dll)));
        assert!(row.ok, "a valid per-user registration must pass");
        assert!(row.detail.contains("per-user HKCU"), "{}", row.detail);
        assert!(row.detail.contains("TIP registered"), "{}", row.detail);

        let missing = dir.join("missing.dll");
        let row = registration_row(&x, Some((Hive::Machine, &missing)));
        assert!(!row.ok, "a missing DLL must fail");
        assert!(row.detail.contains("per-machine HKLM"), "{}", row.detail);
        assert!(
            row.detail.contains("Registered DLL is missing"),
            "{}",
            row.detail
        );
        assert!(matches!(row.repair, Repair::Elevated(_)));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dictionary_dev_candidate_reaches_repo_root() {
        // From `target\debug\AvroKeyboard.dll` the dev candidate must be
        // `<root>\data\Database.db3` (three climbs), not `target\data`.
        let base = std::path::Path::new("Z:\\repo\\target\\debug\\AvroKeyboard.dll");
        let cands = dictionary_candidates(base);
        assert_eq!(
            cands[1],
            std::path::Path::new("Z:\\repo\\data\\Database.db3")
        );
        // Installed candidate stays beside the DLL.
        assert_eq!(
            cands[0],
            std::path::Path::new("Z:\\repo\\target\\debug\\data\\Database.db3")
        );
    }

    /// The Bangla probe renders Bangla row names (the default stays English).
    #[test]
    fn bangla_probe_translates_row_names() {
        let en = probe(Lang::En);
        let bn = probe(Lang::Bn);
        assert_eq!(en.len(), bn.len());
        assert!(bn.iter().any(|r| r.name == "অভিধান"));
        assert!(en.iter().any(|r| r.name == "Dictionary"));
        // No Bangla leaks into the English probe.
        assert!(en
            .iter()
            .all(|r| r.name.is_ascii() || r.name == "Active input"));
    }
}

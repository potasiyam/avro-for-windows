//! Home-page health card: one probe per install layer, each with an
//! in-process repair where one exists unelevated. Registration repairs copy
//! the exact elevated `regsvr32` command to the clipboard (spawning
//! elevation from this exe is auto-dismissed). Probes run at launch and on
//! demand, never per frame.

use windows_registry::LOCAL_MACHINE;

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
    reg_ok: &'static str,
    reg_missing: &'static str,
    reg_none: &'static str,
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
                reg_ok: "TIP registered",
                reg_missing: "Registered DLL is missing: {}. Reinstall or re-register.",
                reg_none: "TIP is not registered.",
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
                reg_ok: "TIP সিস্টেমে নিবন্ধিত",
                reg_missing: "নিবন্ধিত DLL ডিস্কে নেই ({}). MSI মেরামত করুন বা আবার রেজিস্টার করুন।",
                reg_none: "TIP সিস্টেমে নিবন্ধিত নয় (HKLM\\SOFTWARE\\Classes\\CLSID)।",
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
/// + file stats); called at launch and on explicit re-runs only. Row names
/// and details render in the chosen UI language (paths and command text
/// stay as-is).
pub fn probe(lang: Lang) -> Vec<Row> {
    let x = Text::of(lang);
    let dll = tip_dll_path();
    vec![
        registration_row(&x, dll.as_deref()),
        input_list_row(&x),
        session_row(&x),
        dictionary_row(&x, dll.as_deref()),
        user_dict_row(&x, lang),
    ]
}

/// The registered DLL path (HKLM CLSID InprocServer32 default value).
pub fn tip_dll_path() -> Option<std::path::PathBuf> {
    let key = LOCAL_MACHINE
        .open(&format!(
            "SOFTWARE\\Classes\\CLSID\\{CLSID}\\InprocServer32"
        ))
        .ok()?;
    let value = key.get_string("").ok()?;
    Some(std::path::PathBuf::from(value))
}

/// The DLL next to this exe — both layouts (dev tree `target\debug`, MSI
/// install folder) place `AvroKeyboard.dll` beside `AvroKeyboardConfig.exe`.
fn sibling_dll_path() -> std::path::PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("AvroKeyboard.dll")))
        .unwrap_or_else(|| std::path::PathBuf::from("AvroKeyboard.dll"))
}

fn registration_row(x: &Text, registered: Option<&std::path::Path>) -> Row {
    match registered {
        Some(path) if path.is_file() => Row {
            name: x.registration,
            ok: true,
            detail: format!("{}: {}", x.reg_ok, path.display()),
            repair: Repair::None,
        },
        Some(path) => Row {
            name: x.registration,
            ok: false,
            detail: x.reg_missing.replace("{}", &path.display().to_string()),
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

#[cfg(test)]
mod tests {
    use super::*;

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

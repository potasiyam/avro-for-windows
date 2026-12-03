//! #78 — the standalone-এ route of the `a` search class.
//!
//! The conversion layer never produces এ from `a` (`a` ⇒ আ/া; `e` ⇒ এ), but
//! the candidate-search classes also admit a bare এ for `a` (`r_A` plus the
//! five constants inlining it). A row whose এ belongs to an `e`-typed word —
//! এমই (`emi`), এই (`ei`), এক (`ek`) — therefore surfaced for `a`-typed
//! inputs (`ami`, `ai`, `ak`) it can never be spelled for.
//!
//! The recorded divergence drops that route from the search pattern
//! (`regexbuilder::english_to_regex_without_standalone_e`); the generated
//! `r_*` table stays untouched and classic's pattern remains reachable for
//! the parity/comparison harness.
//!
//! The #81 adjudication ruled every audited row KEEP — no data change, the
//! DB stays byte-identical to upstream. So the live witnesses are the rows
//! that are in the committed DB: ভএল, এমই, এই, এক, এর, এস, এত, এড, এগ, এজ,
//! এক্স … Every expectation below is measured against the committed DB
//! (2026-11-11).
//!
//! Needs the real DB (loud skip otherwise) — the shipped dictionary rows are
//! what the assertions are about.

use std::path::{Path, PathBuf};

use avro_keyboard_parser::bangla::{
    B_BH, B_DD, B_E, B_G, B_HASANTA, B_I, B_J, B_K, B_L, B_M, B_R, B_S, B_T,
};
use avro_keyboard_parser::phonetic_search::{
    regex_and_search, regex_and_search_without_standalone_e,
};
use avro_keyboard_parser::{Autocorrect, Engine, EngineOptions, PhoneticMode, WordDb};

fn repo_data(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../data/{name}"))
}

fn real_db_available() -> bool {
    matches!(std::fs::metadata(repo_data("Database.db3")), Ok(m) if m.len() > 0)
}

/// Loud skip guard (a silent pass on the placeholder DB would hide a wrong
/// expectation).
macro_rules! require_real_db {
    () => {
        if !real_db_available() {
            eprintln!(
                "SKIP: data/Database.db3 is missing/0-byte on this clone; \
                 the a-route test needs the real DB"
            );
            return;
        }
    };
}

fn engine() -> Engine {
    let mut e = Engine::new(EngineOptions {
        phonetic_mode: PhoneticMode::Dict,
        autocorrect: true,
        smart_rank: false,
        ..Default::default()
    });
    e.attach_db(WordDb::open(&repo_data("Database.db3")).expect("open Database.db3"));
    e.with_autocorrect(Autocorrect::load(&repo_data("autodict.dct")));
    e
}

fn typed(e: &mut Engine, word: &str) -> Vec<String> {
    e.reset();
    for c in word.chars() {
        e.translate(c);
    }
    e.last_candidates().to_vec()
}

/// The a-route witnesses: (a-typed input, e-typed input, the এ-row the `a`
/// class must NOT offer but the `e` class must still reach).
///
/// Measured against the committed DB: every `a_*` list excludes the row,
/// every `e_*` list includes it (2026-11-11). The rows are built from the
/// bangla.rs constants, never typed literals.
fn witnesses() -> Vec<(&'static str, &'static str, String)> {
    vec![
        ("a", "e", format!("{B_E}")),                        // এ
        ("ai", "ei", format!("{B_E}{B_I}")),                 // এই
        ("ami", "emi", format!("{B_E}{B_M}{B_I}")),          // এমই
        ("ak", "ek", format!("{B_E}{B_K}")),                 // এক
        ("ar", "er", format!("{B_E}{B_R}")),                 // এর
        ("as", "es", format!("{B_E}{B_S}")),                 // এস
        ("at", "et", format!("{B_E}{B_T}")),                 // এত
        ("ad", "ed", format!("{B_E}{B_DD}")),                // এড
        ("ag", "eg", format!("{B_E}{B_G}")),                 // এগ
        ("aj", "ej", format!("{B_E}{B_J}")),                 // এজ
        ("ax", "ex", format!("{B_E}{B_K}{B_HASANTA}{B_S}")), // এক্স
    ]
}

#[test]
fn a_typed_input_does_not_offer_the_e_route_rows() {
    require_real_db!();
    // The maintainer's rule: an `a`-typed input may not offer a row whose
    // এ belongs to an `e`-typed word — the conversion never spells এ from
    // `a` (`a` ⇒ আ/া; `e` ⇒ এ), so the row can never be spelled for.
    let mut e = engine();
    for (a_input, _e_input, row) in witnesses() {
        let list = typed(&mut e, a_input);
        assert!(
            !list.contains(&row),
            "{a_input}: {row} must not be offered (a-route removed): {list:?}"
        );
    }
}

#[test]
fn e_typed_input_still_offers_the_e_route_rows() {
    require_real_db!();
    // The counterpart pin: only the `a`-route is cut. Every এ-form the
    // a-chain could spell stays reachable through its e-typed spelling.
    let mut e = engine();
    for (_a_input, e_input, row) in witnesses() {
        let list = typed(&mut e, e_input);
        assert!(
            list.contains(&row),
            "{e_input}: {row} must still be offered (e-route intact): {list:?}"
        );
    }
}

#[test]
fn valo_and_bhalo_do_not_offer_the_e_route_row() {
    require_real_db!();
    // The headline case from the issue. ভএল IS in the committed DB (the #81
    // adjudication ruled it KEEP — a real word, a medieval spelling of হলো),
    // so for `valo`/`bhalo` the a-route removal is what keeps the row out of
    // the list. The `e`-route still spells the row for its own input.
    let mut e = engine();
    let row = format!("{B_BH}{B_E}{B_L}"); // ভএল
    for input in ["valo", "bhalo"] {
        let list = typed(&mut e, input);
        assert!(
            !list.contains(&row),
            "{input}: ভএল must not be offered: {list:?}"
        );
    }
    for input in ["voel", "bhoel"] {
        let list = typed(&mut e, input);
        assert!(
            list.contains(&row),
            "{input}: ভএল must still be offered (e-route intact): {list:?}"
        );
    }
}

#[test]
fn the_filter_only_ever_removes_rows_carrying_a_standalone_e() {
    require_real_db!();
    // Invariant: the classic-parity list minus the filtered list may only
    // contain rows that carry a standalone এ — the a-route-only rows. Any
    // other difference would mean the divergence reached beyond its target.
    //
    // The input list carries the LIVE witnesses (the filter must actually
    // drop a row there — without them this invariant is vacuous) plus the
    // classic battery words (where the filter must drop nothing).
    let db = WordDb::open(&repo_data("Database.db3")).expect("open Database.db3");
    let mut inputs: Vec<&str> = witnesses().iter().map(|(a, _, _)| *a).collect();
    inputs.extend([
        "abong", "valo", "bhalo", "voel", "bhoel", "ami", "korrmo", "bhai", "bangla", "dhaka",
        "shathe", "kajla", "bishon", "roja", "taka", "probdoy",
    ]);
    for input in inputs {
        let classic = regex_and_search(input, &db);
        let filtered = regex_and_search_without_standalone_e(input, &db);
        for w in &classic {
            if filtered.contains(w) {
                continue;
            }
            assert!(
                w.contains(B_E),
                "{input}: removed row {w:?} carries no standalone এ — the \
                 a-route filter removed more than its target"
            );
        }
        for w in &filtered {
            assert!(
                classic.contains(w),
                "{input}: filtered list invented {w:?} (not in classic parity)"
            );
        }
    }
}

/// Dev-box comparison harness (old solution vs new solution).
///
/// Run: `cargo test -p avro-keyboard-parser --test a_route_divergence -- --ignored --nocapture`
/// Prints, per input: the classic 5.7 report list (the OLD solution's
/// verified ground truth, where the input is a battery word), our
/// classic-parity list (what we ship today) and the filtered list (the NEW
/// solution) — plus the removed rows, which are the divergence's whole
/// footprint.
#[test]
#[ignore = "comparison harness: run with --ignored --nocapture on the dev box"]
fn compare_old_and_new_candidate_lists() {
    require_real_db!();
    let db = WordDb::open(&repo_data("Database.db3")).expect("open Database.db3");
    // The verified classic report = the old solution's ground truth.
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/classic_report_56_57.txt");
    let mut classic_report: std::collections::HashMap<String, Vec<String>> =
        std::collections::HashMap::new();
    if let Ok(text) = std::fs::read_to_string(&fixture) {
        let mut word = String::new();
        for line in text.lines() {
            if let Some(w) = line.strip_prefix("WORD: ") {
                word = w.trim().to_string();
            } else if line.trim_start().starts_with("5.7 list") {
                if let Some((_, v)) = line.split_once(':') {
                    let v = v.split(" [").next().unwrap_or(v);
                    let items: Vec<String> = v
                        .split('|')
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect();
                    classic_report.insert(word.clone(), items);
                }
            }
        }
    }
    let mut inputs: Vec<&str> = witnesses().iter().map(|(a, _, _)| *a).collect();
    inputs.extend([
        "abong", "valo", "bhalo", "voel", "bhoel", "korrmo", "bhai", "bangla", "dhaka", "shathe",
        "kajla", "bishon", "roja", "taka", "probdoy", "bhaier", "kotha", "shok", "bhalu", "bhaloi",
        "bhala", "bhawal",
    ]);
    for input in inputs {
        let classic = regex_and_search(input, &db);
        let filtered = regex_and_search_without_standalone_e(input, &db);
        let removed: Vec<&String> = classic.iter().filter(|w| !filtered.contains(*w)).collect();
        println!("INPUT {input}");
        if let Some(report) = classic_report.get(input) {
            println!("  old (classic 5.7 report): {:?}", report);
        } else {
            println!("  old (classic 5.7 report): (not a battery word)");
        }
        println!("  old (our classic parity) : {:?}", classic);
        println!("  new (a-route free)       : {:?}", filtered);
        println!("  removed                  : {:?}", removed);
    }
}

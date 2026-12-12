//! #25 — SmartRank must order the WHOLE Bengali candidate list by LM weight
//! (raw English last) and default-select row 0; classic order stays intact
//! when SmartRank is off or no LM is attached.
//!
//! Real-DB facts (committed Database.db3): `ekta` classic list is
//! [এক্টা, একতা, একটা, ekta] (issue #25 shows the same four rows in a
//! different tie order) with the default selection on row 1 though the LM
//! has never seen row 0. Verified unigrams: একটা=79599, একতা=396, এক্টা=0.
//!
//! Needs the real DB (loud skip otherwise); the LM is a local test model so
//! no LM pack is required.

use std::path::{Path, PathBuf};

use avro_keyboard_parser::bangla::{
    B_AA, B_AAKAR, B_B, B_E, B_HASANTA, B_I, B_IIKAR, B_IKAR, B_K, B_M, B_T, B_TT, B_UKAR,
};
use avro_keyboard_parser::{
    Autocorrect, Engine, EngineOptions, LanguageModel, PhoneticMode, WordDb,
};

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
                 the #25 candidate-order test needs the real DB"
            );
            return;
        }
    };
}

struct TestLm {
    uni: Vec<(String, u32)>,
}

impl TestLm {
    fn new(uni: &[(&String, u32)]) -> Self {
        Self {
            uni: uni.iter().map(|(k, v)| ((*k).clone(), *v)).collect(),
        }
    }
}

impl LanguageModel for TestLm {
    fn unigram(&self, w: &str) -> u32 {
        self.uni.iter().find(|(k, _)| k == w).map_or(0, |(_, v)| *v)
    }
    fn bigram(&self, _p: &str, _w: &str) -> u32 {
        0
    }
    fn successors(&self, _c: &[&str], _k: usize) -> Vec<String> {
        Vec::new()
    }
}

fn engine(smart_rank: bool, lm: Option<TestLm>) -> Engine {
    let mut e = Engine::new(EngineOptions {
        phonetic_mode: PhoneticMode::Dict,
        smart_rank,
        ..Default::default()
    });
    e.attach_db(WordDb::open(&repo_data("Database.db3")).expect("open Database.db3"));
    e.with_autocorrect(Autocorrect::load(&repo_data("autodict.dct")));
    if let Some(lm) = lm {
        e.attach_lm(std::sync::Arc::new(lm));
    }
    e
}

fn typed(e: &mut Engine, word: &str) -> String {
    let mut out = String::new();
    for c in word.chars() {
        out = e.translate(c);
    }
    out
}

/// The real-DB rows of `ekta`, built from bangla constants.
fn ekta_rows() -> (String, String, String) {
    (
        format!("{B_E}{B_K}{B_TT}{B_AAKAR}"),           // একটা
        format!("{B_E}{B_K}{B_T}{B_AAKAR}"),            // একতা
        format!("{B_E}{B_K}{B_HASANTA}{B_T}{B_AAKAR}"), // এক্টা
    )
}

/// The issue's exact target: LM+SmartRank orders the whole Bengali list by
/// unigram descending; the raw English row stays last; row 0 is selected.
#[test]
fn ekta_is_lm_ordered_with_row_zero_selected() {
    require_real_db!();
    let (ekta, ekta_alt, ekta_half) = ekta_rows();
    let mut e = engine(
        true,
        Some(TestLm::new(&[
            (&ekta, 79599),
            (&ekta_alt, 396),
            (&ekta_half, 0),
        ])),
    );
    let committed = typed(&mut e, "ekta");
    assert_eq!(
        e.last_candidates(),
        &[ekta.clone(), ekta_alt, ekta_half, "ekta".to_string()],
        "whole Bengali list ordered by LM unigram, raw English last"
    );
    assert_eq!(committed, ekta, "row 0 is the default selection");
    assert_eq!(e.selected_index(), Some(0));
}

/// The raw English row is excluded from ranking even when the LM scores it
/// HIGHEST: it is popped before the sort and re-appended last, so a
/// high-scoring latin string can never become row 0 (which the default
/// selection would then commit).
#[test]
fn english_row_stays_last_even_when_the_lm_scores_it_highest() {
    require_real_db!();
    let (ekta, ekta_alt, ekta_half) = ekta_rows();
    let mut e = engine(
        true,
        Some(TestLm::new(&[
            (&ekta, 79599),
            (&ekta_alt, 396),
            (&ekta_half, 0),
            (&"ekta".to_string(), 999_999),
        ])),
    );
    let committed = typed(&mut e, "ekta");
    assert_eq!(
        e.last_candidates(),
        &[ekta.clone(), ekta_alt, ekta_half, "ekta".to_string()],
        "the raw English row stays last despite the top LM score"
    );
    assert_eq!(committed, ekta, "row 0 stays a Bengali candidate");
    assert_eq!(e.selected_index(), Some(0));
}

/// SmartRank OFF keeps the classic order and the classic default selection
/// (row 1 for ekta) even with an LM attached.
#[test]
fn ekta_classic_order_when_smartrank_is_off() {
    require_real_db!();
    let (ekta, ekta_alt, ekta_half) = ekta_rows();
    let classic = vec![
        ekta_half,
        ekta_alt.clone(),
        ekta.clone(),
        "ekta".to_string(),
    ];
    for lm in [None, Some(TestLm::new(&[(&ekta, 79599)]))] {
        let mut e = engine(false, lm);
        let committed = typed(&mut e, "ekta");
        assert_eq!(
            e.last_candidates(),
            classic.as_slice(),
            "classic order must stay byte-identical"
        );
        assert_eq!(committed, ekta_alt, "classic DICT selection = w[0]");
        assert_eq!(e.selected_index(), Some(1));
    }
}

/// SmartRank ON without an LM is the classic pipeline, byte-identical.
#[test]
fn ekta_classic_order_without_lm() {
    require_real_db!();
    let (ekta, ekta_alt, ekta_half) = ekta_rows();
    let mut e = engine(true, None);
    let committed = typed(&mut e, "ekta");
    assert_eq!(
        e.last_candidates(),
        &[ekta_half, ekta_alt.clone(), ekta, "ekta".to_string()]
    );
    assert_eq!(committed, ekta_alt);
    assert_eq!(e.selected_index(), Some(1));
}

/// ami: the LM's preferred row is the second classic row → it must lead and
/// be selected (the old code pinned T1 first and only reordered `w`).
#[test]
fn ami_is_lm_ordered_with_row_zero_selected() {
    require_real_db!();
    let ami = format!("{B_AA}{B_M}{B_IKAR}"); // আমি
    let amoi = format!("{B_AA}{B_M}{B_I}"); // আমই

    let mut e = engine(true, Some(TestLm::new(&[(&ami, 10), (&amoi, 100)])));
    let committed = typed(&mut e, "ami");
    assert_eq!(e.last_candidates(), &[amoi.clone(), ami, "ami".to_string()]);
    assert_eq!(committed, amoi);
    assert_eq!(e.selected_index(), Some(0));
}

/// tumi: a 4-row Bengali list, the LM's top row is the classic LAST one.
#[test]
fn tumi_is_lm_ordered_with_row_zero_selected() {
    require_real_db!();
    let tumi = format!("{B_T}{B_UKAR}{B_M}{B_IKAR}"); // তুমি
    let tumoi = format!("{B_T}{B_UKAR}{B_M}{B_I}"); // তুমই
    let tumbi = format!("{B_T}{B_UKAR}{B_M}{B_HASANTA}{B_B}{B_IKAR}"); // তুম্বি
    let tumbii = format!("{B_T}{B_UKAR}{B_M}{B_HASANTA}{B_B}{B_IIKAR}"); // তুম্বী

    let mut e = engine(
        true,
        Some(TestLm::new(&[
            (&tumi, 10),
            (&tumoi, 5),
            (&tumbi, 1),
            (&tumbii, 100),
        ])),
    );
    let committed = typed(&mut e, "tumi");
    assert_eq!(
        e.last_candidates(),
        &[tumbii.clone(), tumi, tumoi, tumbi, "tumi".to_string()]
    );
    assert_eq!(committed, tumbii);
    assert_eq!(e.selected_index(), Some(0));
}

/// Ties in LM score keep the classic relative order (stable sort).
#[test]
fn lm_ties_keep_classic_relative_order() {
    require_real_db!();
    let (ekta, ekta_alt, ekta_half) = ekta_rows();
    // All-zero unigrams: every score ties → classic order survives.
    let mut e = engine(true, Some(TestLm::new(&[])));
    typed(&mut e, "ekta");
    assert_eq!(
        e.last_candidates(),
        &[ekta_half, ekta_alt, ekta, "ekta".to_string()],
        "stable sort: ties keep classic order"
    );
    assert_eq!(e.selected_index(), Some(0), "LM mode still selects row 0");
}

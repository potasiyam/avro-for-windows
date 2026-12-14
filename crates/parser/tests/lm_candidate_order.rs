//! #25 — SmartRank must order the WHOLE Bengali candidate list by LM weight
//! (raw English last) and default-select row 0; classic order stays intact
//! when SmartRank is off or no LM is attached.
//!
//! Real-DB facts (committed Database.db3): `ekta` classic list is
//! [এক্টা, একতা, একটা, ekta] (issue #25 shows the same four rows in a
//! different tie order) with the default selection on row 1 though the LM
//! has never seen row 0. Verified unigrams, measured from the real data/lm
//! pack (lm-pack-v1): একটা=79599, একতা=396, এক্টা=0 — the TestLm scores in
//! these tests reproduce them.
//!
//! Needs the real DB (loud skip otherwise). The order tests use the shared
//! deterministic TestLm (`tests/common`) so no LM pack is required; the
//! real-LM variant skips loudly without data/lm (`common::require_real_lm!`).

use avro_keyboard_parser::bangla::{
    B_0, B_1, B_AA, B_AAKAR, B_B, B_E, B_HASANTA, B_I, B_IIKAR, B_IKAR, B_K, B_M, B_S, B_SH, B_T,
    B_TH, B_TT, B_UKAR,
};
use avro_keyboard_parser::{Autocorrect, Engine, EngineOptions, PhoneticMode, WordDb};

#[macro_use]
mod common;

use common::TestLm;

fn engine(smart_rank: bool, lm: Option<TestLm>) -> Engine {
    let mut e = Engine::new(EngineOptions {
        phonetic_mode: PhoneticMode::Dict,
        smart_rank,
        ..Default::default()
    });
    e.attach_db(WordDb::open(&common::db_path()).expect("open Database.db3"));
    e.with_autocorrect(Autocorrect::load(&common::repo_data("autodict.dct")));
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

/// The same `ekta` order with the REAL LM: the TestLm scores above are this
/// pack's measured unigrams (lm-pack-v1), so the shipped model must agree on
/// the invariants. The exact unigram counts are a moving target across pack
/// updates, so only row 0, the trailing English row, and the selection are
/// asserted.
#[test]
fn ekta_is_lm_ordered_with_the_real_lm() {
    require_real_db!();
    let lm = require_real_lm!();
    let (ekta, _ekta_alt, _ekta_half) = ekta_rows();
    let mut e = Engine::new(EngineOptions {
        phonetic_mode: PhoneticMode::Dict,
        smart_rank: true,
        ..Default::default()
    });
    e.attach_db(WordDb::open(&common::db_path()).expect("open Database.db3"));
    e.with_autocorrect(Autocorrect::load(&common::repo_data("autodict.dct")));
    e.attach_lm(std::sync::Arc::new(lm));

    let committed = typed(&mut e, "ekta");
    let list = e.last_candidates();
    assert_eq!(list[0], ekta, "the shipped LM ranks ekta first");
    assert_eq!(
        list.last(),
        Some(&"ekta".to_string()),
        "the raw English row stays last"
    );
    assert_eq!(committed, ekta, "row 0 is the default selection");
    assert_eq!(e.selected_index(), Some(0));
}

/// Single letter: `mid_len == 1` keeps classic `SelectFirstItem = T1` even
/// when the LM ranks a dictionary row higher (the `mid_len > 1` carve-out).
#[test]
fn single_letter_keeps_classic_t1_selection_with_lm() {
    require_real_db!();
    let t1 = B_S.to_string(); // স
    let sh = B_SH.to_string(); // শ
                               // Deliberately huge: no real unigram can outrank it, so if the
                               // `mid_len == 1` carve-out ever stops applying, শ wins visibly.
    let mut e = engine(true, Some(TestLm::new(&[(&sh, 999_999)])));
    let committed = typed(&mut e, "s");
    assert_eq!(committed, t1, "mid_len == 1 keeps SelectFirstItem = T1");
    assert_eq!(e.selected_index(), Some(0));
    assert_eq!(
        e.last_candidates()[0],
        t1,
        "the single-letter list is not reranked"
    );
}

/// #47: autocorrect fires (`10th` → T1=১০ম, T2=১০থ) and the LM strongly
/// prefers the un-autocorrected row. The autocorrected row must still be
/// pinned at index 0 and selected: SmartRank may not demote it.
#[test]
fn autocorrected_row_is_pinned_first_under_smartrank() {
    require_real_db!();
    let t1 = format!("{B_1}{B_0}{B_M}"); // ১০ম (autocorrect ON)
    let t2 = format!("{B_1}{B_0}{B_TH}"); // ১০থ (autocorrect OFF)
    assert_ne!(t1, t2, "the test input must actually trigger autocorrect");
    let mut e = engine(true, Some(TestLm::new(&[(&t2, 999_999), (&t1, 0)])));
    let committed = typed(&mut e, "10th");
    assert_eq!(
        e.last_candidates(),
        &[t1.clone(), t2, "10th".to_string()],
        "T1 is pinned at index 0, the rest stays LM-ordered, English last"
    );
    assert_eq!(committed, t1, "the pinned row is the default selection");
    assert_eq!(e.selected_index(), Some(0));
}

/// #47 companion: when autocorrect does NOT fire (T1 == T2) the LM order is
/// exactly what it was before the pin existed.
#[test]
fn no_autocorrect_fire_keeps_the_lm_order() {
    require_real_db!();
    let (ekta, ekta_alt, ekta_half) = ekta_rows();
    // `ekta` is not an autocorrect entry: T1 == T2, so nothing is pinned.
    let mut e = engine(
        true,
        Some(TestLm::new(&[
            (&ekta, 10),
            (&ekta_alt, 100),
            (&ekta_half, 1),
        ])),
    );
    let committed = typed(&mut e, "ekta");
    assert_eq!(
        e.last_candidates(),
        &[ekta_alt.clone(), ekta, ekta_half, "ekta".to_string()],
        "the pure LM order survives untouched"
    );
    assert_eq!(committed, ekta_alt);
    assert_eq!(e.selected_index(), Some(0));
}

/// #47 companion: SmartRank off keeps the classic precedence table, where
/// autocorrect beats the dictionary row the LM would otherwise prefer.
#[test]
fn autocorrect_still_wins_with_smartrank_off() {
    require_real_db!();
    let t1 = format!("{B_1}{B_0}{B_M}"); // ১০ম
    let t2 = format!("{B_1}{B_0}{B_TH}"); // ১০থ
    let mut e = engine(false, Some(TestLm::new(&[(&t2, 999_999)])));
    let committed = typed(&mut e, "10th");
    assert_eq!(committed, t1, "classic: autocorrect beats the dictionary");
    assert_eq!(e.selected_index(), Some(0));
}

/// #47 companion: with the autocorrect OPTION off the dictionary can still
/// change T1 internally, but classic selects T2 - so SmartRank must not pin T1.
#[test]
fn autocorrect_option_off_does_not_pin() {
    require_real_db!();
    let t1 = format!("{B_1}{B_0}{B_M}"); // ১০ম
    let t2 = format!("{B_1}{B_0}{B_TH}"); // ১০থ
    let mut e = Engine::new(EngineOptions {
        phonetic_mode: PhoneticMode::Dict,
        smart_rank: true,
        autocorrect: false,
        ..Default::default()
    });
    e.attach_db(WordDb::open(&common::db_path()).expect("open Database.db3"));
    e.with_autocorrect(Autocorrect::load(&common::repo_data("autodict.dct")));
    e.attach_lm(std::sync::Arc::new(TestLm::new(&[(&t2, 999_999)])));
    let committed = typed(&mut e, "10th");
    assert_eq!(
        e.last_candidates()[0],
        t2,
        "option off: the LM order stands, T1 is not pinned"
    );
    assert_eq!(committed, t2, "classic selects T2 when autocorrect is off");
    assert_ne!(e.last_candidates()[0], t1);
}

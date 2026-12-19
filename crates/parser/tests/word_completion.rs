//! Word completion (`WordCompletion`): mid-composition, offer FULL
//! dictionary words extending the typed prefix (`bhal` also lists ভালো).
//! Rank-then-cap; exact rows stay first and keep the default selection; off
//! = byte-identical classic. Needs the real DB (loud skips, §placeholder-db);
//! ranking assertions need data/lm and skip gracefully without it.

use avro_keyboard_parser::lm::FstLm;
use avro_keyboard_parser::{Engine, EngineOptions, PhoneticMode, WordDb};

#[macro_use]
mod common;

fn engine_with(wc: bool, lm: Option<std::sync::Arc<FstLm>>) -> Engine {
    let mut e = Engine::new(EngineOptions {
        phonetic_mode: PhoneticMode::Dict,
        word_completion: wc,
        ..Default::default()
    });
    e.attach_db(WordDb::open(&common::db_path()).expect("real db"));
    if let Some(lm) = lm {
        e.attach_lm(lm);
    }
    e
}

fn engine(wc: bool, with_lm: bool) -> Engine {
    let lm = if with_lm {
        FstLm::open(&common::lm_dir()).map(std::sync::Arc::new)
    } else {
        None
    };
    engine_with(wc, lm)
}

fn typed(e: &mut Engine, word: &str) -> Vec<String> {
    for c in word.chars() {
        e.translate(c);
    }
    e.last_candidates().to_vec()
}

#[test]
fn mid_word_prefix_gains_full_word_candidates() {
    require_real_db!();
    let lm = std::sync::Arc::new(require_real_lm!());
    let mut e = engine_with(true, Some(lm));
    let list = typed(&mut e, "bhal");
    // ভালো matches the UNANCHORED prefix pattern ^bhal (its phoneme
    // sequence ভ-া-ল-ো starts with ভ-া-ল) — exact scanning can't reach it.
    let intended = e.convert("bhalO");
    assert!(
        list.contains(&intended),
        "completion must offer {intended} for prefix bhal, got {list:?}"
    );
}

#[test]
fn completion_off_keeps_classic_exact_only() {
    require_real_db!();
    let off_list = typed(&mut engine(false, true), "bhal");
    let intended = engine(false, true).convert("bhalO");
    assert!(
        !off_list.contains(&intended),
        "off = classic: no full-word extensions, got {off_list:?}"
    );
}

#[test]
fn exact_rows_stay_before_completions_and_keep_selection() {
    require_real_db!();
    let lm = std::sync::Arc::new(require_real_lm!());
    let mut e = engine_with(true, Some(lm));
    let list = typed(&mut e, "bhal");
    let exact = e.convert("bhal"); // ভাল — the exact match
    let full = e.convert("bhalO"); // ভালো — a completion
    let i_exact = list
        .iter()
        .position(|c| *c == exact)
        .expect("exact present");
    let i_full = list
        .iter()
        .position(|c| *c == full)
        .expect("completion present");
    assert!(i_exact < i_full, "exact row must precede completions");
    // the default selection stays on an exact row — space must commit what
    // classic would have committed, not a guess
    let sel = e.selected_index().expect("selection");
    assert_eq!(list[sel], exact, "default selection = the exact match");
}

#[test]
fn completion_is_lean() {
    require_real_db!();
    // The WHOLE list stays under 10 — completion budget = list target minus
    // the classic rows already present.
    let mut on = engine(true, true);
    let mut off = engine(false, true);
    let on_list = typed(&mut on, "bha");
    let off_list = typed(&mut off, "bha");
    let new_rows = on_list.iter().filter(|c| !off_list.contains(*c)).count();
    assert!(
        new_rows <= 6,
        "at most 6 completion rows beyond classic, got {new_rows} in {on_list:?}"
    );
    assert!(on_list.len() <= 9, "total under 10, got {}", on_list.len());
}

#[test]
fn prefix_chain_slimming_one_slot_per_typing_path() {
    require_real_db!();
    // bha listed ভারত AND ভারতীয় — two slots for one typing path; no word
    // plus its script-extension may both appear (the longer defers per key).
    let has_lm = FstLm::open(&common::lm_dir()).is_some();
    if !has_lm {
        eprintln!("skip: no lm blobs — slimming is rank-driven");
        return;
    }
    let mut e = engine(true, true);
    let mut off = engine(false, true);
    let list = typed(&mut e, "bha");
    let off_list = typed(&mut off, "bha");
    let comps: Vec<&String> = list.iter().filter(|c| !off_list.contains(*c)).collect();
    assert!(!comps.is_empty(), "completions present");
    for (i, a) in comps.iter().enumerate() {
        for b in comps.iter().skip(i + 1) {
            assert!(
                !(a.starts_with(b.as_str()) || b.starts_with(a.as_str())),
                "chain pair {a} / {b} — one slot per typing path"
            );
        }
    }
}

#[test]
fn short_prefix_ranks_common_full_words_first() {
    require_real_db!();
    let has_lm = FstLm::open(&common::lm_dir()).is_some();
    if !has_lm {
        eprintln!("skip: no lm blobs at data/lm — ranking not testable");
        return;
    }
    let mut e = engine(true, true);
    let mut off = engine(false, true);
    let list = typed(&mut e, "bha");
    let off_list = typed(&mut off, "bha");
    let bhalo = e.convert("bhalO");
    // the FIRST completion row must be ভালো — the family's most common word.
    let first_completion = list
        .iter()
        .position(|c| !off_list.contains(c))
        .expect("completions present");
    assert_eq!(
        list[first_completion], bhalo,
        "top completion = ভালো, list {list:?}"
    );
}

#[test]
fn smartrank_ranks_bhalo_first_and_the_a_route_row_absent() {
    require_real_db!();
    let lm = std::sync::Arc::new(require_real_lm!());
    // #78: `valo`'s classic bucket carries ভএল — reachable only through the
    // standalone-এ route of the `a` regex class (the `a` class contains এ
    // while the conversion never spells এ from `a`). That route is removed,
    // so ভএল must not surface for `valo` at all; `voel`/`bhoel` still reach
    // the row through the `e`-route (pinned in a_route_divergence.rs).
    //
    // With the pack attached the whole-list rerank (#25) puts ভালো first
    // overall (TituLM uni=64955 vs ভাল's 19261, 2026-11-10 experiment) -
    // T1 included, not only the dict rows; without the pack the classic
    // order returns and this assert would mis-fire — hence the loud skip
    // above.
    //
    // The classic multiset itself stays pinned by the classic_pipeline_battery
    // against the untouched 5.7 fixture.
    use avro_keyboard_parser::bangla::{B_AAKAR, B_BH, B_E, B_L, B_O, B_OKAR};
    let mut e = Engine::new(EngineOptions {
        phonetic_mode: PhoneticMode::Dict,
        word_completion: true,
        smart_rank: true,
        ..Default::default()
    });
    e.attach_db(WordDb::open(&common::db_path()).expect("real db"));
    e.attach_lm(lm);
    let a_route_row = format!("{}{}{}", B_BH, B_E, B_L); // ভএল
    let bhalo = format!("{}{}{}{}", B_BH, B_AAKAR, B_L, B_OKAR); // ভালো
    let list = typed(&mut e, "valo");
    // #78: ভএল must not surface at all — the standalone-এ route of the `a`
    // class is gone, so an `a`-typed input can no longer spell it — and ভালো
    // is the first suggestion overall.
    assert!(
        !list.contains(&a_route_row),
        "ভএল must not surface for `valo` (a-route removed): {list:?}"
    );
    let p_bhalo = list
        .iter()
        .position(|c| *c == bhalo)
        .expect("ভালো present in the dict rows");
    assert_eq!(p_bhalo, 0, "ভালো must be the first suggestion: {list:?}");
    assert_eq!(list[0], bhalo, "visible suggestion #1 = ভালো: {list:?}");
    // Relative rerank contract: a corpus-ABSENT row that SURVIVES the
    // a-route filter must sink below the corpus-present ভালো ONLY because
    // of the rerank — ভালও (TituLM uni=0, calibration in data/README.md;
    // no standalone এ, so not a-route-removed) sits AHEAD of ভালো in the
    // classic LD order, so this assert fails if the rerank is off or gone.
    let corpus_absent = format!("{}{}{}{}", B_BH, B_AAKAR, B_L, B_O); // ভালও
    let p_corpus_absent = list
        .iter()
        .position(|c| *c == corpus_absent)
        .expect("ভালও present in the filtered dict rows");
    assert!(
        p_bhalo < p_corpus_absent,
        "rerank watchdog: corpus-present ভালো must outrank corpus-absent ভালও (the classic order has it the other way): {list:?}"
    );
}

/// #57: a completion must never outrank the EXACT dictionary row for the
/// typed buffer. `fiks` used to commit ফিকশন (a completion, LM-favoured)
/// while the direct transliteration ফিক্স sat behind it. Group-aware
/// SmartRank ranks exact rows before completions, so row 0 (and the commit)
/// is the exact row even though its LM unigram is lower.
#[test]
fn fiks_commits_the_exact_row_over_higher_scoring_completions() {
    require_real_db!();
    let lm = std::sync::Arc::new(require_real_lm!());
    let mut e = Engine::new(EngineOptions {
        phonetic_mode: PhoneticMode::Dict,
        word_completion: true,
        smart_rank: true,
        ..Default::default()
    });
    e.attach_db(WordDb::open(&common::db_path()).expect("real db"));
    e.attach_lm(lm.clone());
    // The exact transliteration, computed before the buffer is consumed.
    let exact = e.convert("fiks");
    let mut committed = String::new();
    for c in "fiks".chars() {
        committed = e.translate(c);
    }
    let list = e.last_candidates();
    assert_eq!(
        list[0], exact,
        "the exact dictionary row must head the list: {list:?}"
    );
    assert_eq!(
        committed, exact,
        "space commits the exact row, not a completion"
    );
    assert_eq!(e.selected_index(), Some(0));
    // The scenario is real: the completion rows offered for `fiks` still
    // follow the exact row. Derive them from a no-smartrank engine (as the
    // `bha` test does) instead of accepting any non-exact row (#59 review) -
    // a second transliteration variant would otherwise satisfy the assert
    // even if completions disappeared entirely.
    let classic = typed(&mut engine_with(true, Some(lm.clone())), "fiks");
    let exact_only = typed(&mut engine_with(false, Some(lm.clone())), "fiks");
    let completions: Vec<String> = classic
        .iter()
        .filter(|c| !exact_only.contains(c))
        .cloned()
        .collect();
    assert!(!completions.is_empty(), "completions present: {classic:?}");
    assert!(
        list.iter().skip(1).any(|c| completions.contains(c)),
        "at least one completion row follows the exact row: {list:?}"
    );
}

/// #57 regression guard: with SmartRank ON, every row ABOVE the first
/// completion (ভালো) is an exact dictionary row for the prefix - nothing
/// (junk T1 included) is promoted over the exact group, and the completion
/// order itself is unchanged. For `bha`, T1=ভা is itself an exact row
/// (ভা is in the DB), so the junk-T1 case is covered by
/// `exact_dictionary_row_outranks_a_junk_t1` in lm_candidate_order.rs.
#[test]
fn smartrank_keeps_the_exact_group_above_the_first_completion() {
    require_real_db!();
    let lm = std::sync::Arc::new(require_real_lm!());
    let mut smart = Engine::new(EngineOptions {
        phonetic_mode: PhoneticMode::Dict,
        word_completion: true,
        smart_rank: true,
        ..Default::default()
    });
    smart.attach_db(WordDb::open(&common::db_path()).expect("real db"));
    smart.attach_lm(lm.clone());
    let smart_list = typed(&mut smart, "bha");

    // Classic (SmartRank off) with completions, and the exact-only view.
    let classic = typed(&mut engine_with(true, Some(lm.clone())), "bha");
    let exact_only = typed(&mut engine_with(false, Some(lm.clone())), "bha");
    let completions: Vec<String> = classic
        .iter()
        .filter(|c| !exact_only.contains(c))
        .cloned()
        .collect();
    assert!(!completions.is_empty(), "completions present: {classic:?}");

    let first_completion = smart_list
        .iter()
        .position(|c| completions.contains(c))
        .expect("a completion row survives");
    let bhalo = smart.convert("bhalO");
    assert_eq!(
        smart_list[first_completion], bhalo,
        "the first completion is still the LM's favourite (ভালো): {smart_list:?}"
    );
    // Every row above the first completion is an exact row (never a
    // completion, never a non-dictionary transliteration).
    for row in &smart_list[..first_completion] {
        assert!(
            exact_only.contains(row),
            "{row:?} sits above the first completion but is not an exact row: {smart_list:?}"
        );
    }
    // T1 itself is exact here - so its position above ভালো is legitimate.
    let t1 = smart.convert("bha");
    assert!(
        exact_only.contains(&t1),
        "documented premise: bha's T1 is an exact dictionary row"
    );
}

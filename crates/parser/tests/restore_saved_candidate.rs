//! RestoreSavedCandidate (OUR extension): a remembered CandidateDict pick is
//! INJECTED into the preview list when the regex search can't produce it;
//! off = classic contains() gate, set-identical list. Expectations from the
//! spec (classic has no injection); off-switch tests pin classic behavior.

use avro_keyboard_parser::bangla::{B_AA, B_AAKAR, B_IKAR, B_M, B_R};
use avro_keyboard_parser::{Engine, EngineOptions, PhoneticMode, WordDb};

mod common;

fn ami() -> String {
    format!("{B_AA}{B_M}{B_IKAR}")
}

fn amra() -> String {
    format!("{B_AA}{B_M}{B_R}{B_AAKAR}")
}

fn build(restore: bool, save: bool) -> Engine {
    let mut e = Engine::new(EngineOptions {
        phonetic_mode: PhoneticMode::Dict,
        save_candidate: save,
        restore_saved_candidate: restore,
        ..Default::default()
    });
    e.attach_db(WordDb::open(&common::db_path()).expect("real db"));
    e
}

/// Type `ami` with no memories: the classic commit (the baseline the other
/// tests perturb). Keeps the test honest if the classic pipeline changes.
#[test]
fn baseline_ami_commits_classic_without_memories() {
    let mut e = build(false, true);
    let mut out = String::new();
    for c in "ami".chars() {
        out = e.translate(c);
    }
    assert_eq!(out, ami());
}

#[test]
fn remembered_pick_injected_and_selected_when_search_misses_it() {
    let mut e = build(true, true);
    // আমরা is a real dictionary word the "ami" regex can never produce —
    // a Case-2 word. The memory lives in CandidateOptions.dat, so it is
    // seeded directly (it could never have been picked from the list).
    let saved = amra();
    e.with_candidate_dict(std::iter::once(("ami".to_string(), saved.clone())).collect());

    let mut out = String::new();
    for c in "ami".chars() {
        out = e.translate(c);
    }

    assert_eq!(out, saved, "the remembered pick must be committed");
    let list = e.last_candidates();
    assert!(
        list.iter().filter(|c| *c == &saved).count() == 1,
        "injected exactly once, list: {list:?}"
    );
    assert_eq!(
        list.last(),
        Some(&"ami".to_string()),
        "the raw-English row stays last"
    );
    assert_eq!(
        list.iter().position(|c| *c == saved),
        Some(list.len() - 2),
        "injected row sits right before the raw-English row"
    );
}

#[test]
fn remembered_pick_already_listed_is_not_duplicated() {
    let mut e = build(true, true);
    let saved = ami(); // আমি IS in the classic list for "ami"
    e.with_candidate_dict(std::iter::once(("ami".to_string(), saved.clone())).collect());

    let mut out = String::new();
    for c in "ami".chars() {
        out = e.translate(c);
    }

    assert_eq!(out, saved);
    let list = e.last_candidates();
    assert!(
        list.iter().filter(|c| *c == &saved).count() == 1,
        "no duplicate injection, list: {list:?}"
    );
}

#[test]
fn restore_off_keeps_classic_contains_gate() {
    let mut e = build(false, true);
    let saved = amra();
    e.with_candidate_dict(std::iter::once(("ami".to_string(), saved.clone())).collect());

    let mut out = String::new();
    for c in "ami".chars() {
        out = e.translate(c);
    }

    assert_eq!(out, ami(), "classic commit, not the remembered pick");
    let list = e.last_candidates();
    assert!(
        !list.contains(&saved),
        "switch off = set-identical classic list, list: {list:?}"
    );
}

#[test]
fn restore_requires_save_candidate_to_be_on() {
    // SaveCandidate=NO opts out of the memory feature entirely; Restore must
    // not resurrect entries behind its back.
    let mut e = build(true, false);
    let saved = amra();
    e.with_candidate_dict(std::iter::once(("ami".to_string(), saved.clone())).collect());

    let mut out = String::new();
    for c in "ami".chars() {
        out = e.translate(c);
    }

    assert_eq!(out, ami());
    assert!(!e.last_candidates().contains(&saved));
}

/// Issue #162: picking the raw-English row remembers the English text itself
/// (`candidate_dict[mid] = mid`). On the next compose the restore injection
/// used to add that row right before the unconditional raw-English row, so
/// the preview held it twice. It must appear exactly once.
#[test]
fn english_pick_is_not_duplicated_after_retype() {
    let mut e = build(true, true);

    let mut out = String::new();
    for c in "ami".chars() {
        out = e.translate(c);
    }
    assert_eq!(out, ami(), "baseline: the classic first row is selected");

    let list = e.last_candidates();
    let english_idx = list.len() - 1;
    assert_eq!(
        list[english_idx], "ami",
        "the raw-English row is last, list: {list:?}"
    );
    let picked = e
        .select_candidate(english_idx)
        .expect("the English row is selectable");
    assert_eq!(picked, "ami");
    e.commit(Some(&picked));
    e.reset();

    // Retype the exact same input: the memory now holds the English row.
    for c in "ami".chars() {
        e.translate(c);
    }

    let list = e.last_candidates();
    assert_eq!(
        list.iter().filter(|c| *c == "ami").count(),
        1,
        "the English row must appear exactly once, list: {list:?}"
    );
}

/// SmartRank is a PRODUCT default (ON): a remembered pick must still win the
/// selection when LM ordering is active. The CandidateDict override sits on
/// top of the LM row-0 default, so the memory must beat the LM's preferred
/// row, not just the classic one.
#[test]
fn remembered_pick_wins_selection_when_lm_ordering_is_active() {
    let mut e = Engine::new(EngineOptions {
        phonetic_mode: PhoneticMode::Dict,
        save_candidate: true,
        restore_saved_candidate: true,
        smart_rank: true, // the product default
        ..Default::default()
    });
    e.attach_db(WordDb::open(&common::db_path()).expect("real db"));
    // The LM prefers আমি, the classic first row, over everything else.
    e.attach_lm(std::sync::Arc::new(common::TestLm::top(&ami())));

    let saved = amra();
    e.with_candidate_dict(std::iter::once(("ami".to_string(), saved.clone())).collect());

    let mut out = String::new();
    for c in "ami".chars() {
        out = e.translate(c);
    }

    assert_eq!(out, saved, "the remembered pick wins over the LM's row 0");
    let list = e.last_candidates();
    assert_eq!(
        list[0],
        ami(),
        "LM ordering is active: row 0 is the LM's pick"
    );
    assert_eq!(
        list.iter().position(|c| *c == saved),
        e.selected_index(),
        "the selected index points at the remembered pick"
    );
}

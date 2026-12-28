//! Next-word prediction: the engine-side Predicting state. Hermetic —
//! the three blobs are written in the test (same shape `tools/build_lm`
//! emits). Predictions are the top-k successors of the LAST committed word;
//! `Predict=off`, no LM, or empty history never enters the state; picking
//! inserts `word + " "` and re-predicts from the new history.

use avro_keyboard_parser::bangla::{B_AA, B_IKAR, B_M};
use avro_keyboard_parser::lm::{LanguageModel, NoLm};
use avro_keyboard_parser::{Engine, EngineOptions, FstLm, PhoneticMode};
use fst::{MapBuilder, SetBuilder};
use std::path::Path;

const SEP: char = '\u{1F}';

fn ami() -> String {
    format!("{B_AA}{B_M}{B_IKAR}")
}

/// Build the three blobs in a temp dir (mirrors lm.rs's test writer —
/// fst requires lexicographically sorted inserts).
fn write_blobs(dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    // unigram: ভালো=90, আছি=60 (sorted)
    let mut ub = MapBuilder::memory();
    let mut uni: Vec<(&str, u64)> = vec![("ভালো", 90), ("আছি", 60)];
    uni.sort();
    for (w, c) in &uni {
        ub.insert(*w, *c).unwrap();
    }
    std::fs::write(dir.join("unigram.fst"), ub.into_inner().unwrap()).unwrap();
    // bigram: আমি→ভালো=40, ভালো→আছি=30 (sorted)
    let mut bb = MapBuilder::memory();
    let mut bi: Vec<(String, u64)> = vec![("ভালো", "আছি", 30u64), ("আমি", "ভালো", 40u64)]
        .into_iter()
        .map(|(p, c, n)| (format!("{p}{SEP}{c}"), n))
        .collect();
    bi.sort();
    for (k, n) in &bi {
        bb.insert(k.as_str(), *n).unwrap();
    }
    std::fs::write(dir.join("bigram.fst"), bb.into_inner().unwrap()).unwrap();
    // succ: আমি→[ভালো], ভালো→[আছি] (descending-count byte encoding)
    let mut sb = SetBuilder::memory();
    let mut keys: Vec<Vec<u8>> = vec![
        ("\u{0986}\u{09AE}\u{09BF}", "ভালো", 40u64),
        ("ভালো", "আছি", 30u64),
    ]
    .into_iter()
    .map(|(p, c, n)| {
        let mut k = Vec::new();
        k.extend_from_slice(p.as_bytes());
        k.push(0x1F);
        k.extend_from_slice(&(u64::MAX - n).to_be_bytes());
        k.push(0x1F);
        k.extend_from_slice(c.as_bytes());
        k
    })
    .collect();
    keys.sort();
    for k in &keys {
        sb.insert(k.as_slice()).unwrap();
    }
    std::fs::write(dir.join("succ.fst"), sb.into_inner().unwrap()).unwrap();
}

fn engine_with_lm(predict: bool) -> (Engine, std::path::PathBuf) {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "avro-predict-test-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    write_blobs(&dir);
    let mut e = Engine::new(EngineOptions {
        phonetic_mode: PhoneticMode::Dict,
        predict,
        ..Default::default()
    });
    let lm = FstLm::open(&dir).unwrap();
    e.attach_lm(std::sync::Arc::new(lm));
    (e, dir)
}

#[test]
fn predict_next_returns_top_successors_of_last_commit() {
    let (mut e, dir) = engine_with_lm(true);
    assert!(e.predict_next(3).is_empty(), "no history yet");
    e.commit(Some(&ami()));
    assert_eq!(e.predict_next(3), vec!["ভালো".to_string()]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn enter_predicting_populates_candidates_and_state() {
    let (mut e, dir) = engine_with_lm(true);
    e.commit(Some(&ami()));
    assert!(e.enter_predicting());
    assert!(e.predicting());
    assert_eq!(e.last_candidates(), ["ভালো".to_string()]);
    assert_eq!(e.selected_index(), Some(0));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn predict_off_no_lm_or_empty_history_never_enters() {
    // switch off (LM present)
    let (mut e, dir) = engine_with_lm(false);
    e.commit(Some(&ami()));
    assert!(!e.enter_predicting());
    assert!(!e.predicting());
    let _ = std::fs::remove_dir_all(&dir);

    // no LM (switch on) — inert NoLm gives empty predictions
    let mut e = Engine::new(EngineOptions {
        phonetic_mode: PhoneticMode::Dict,
        predict: true,
        ..Default::default()
    });
    e.attach_lm(std::sync::Arc::new(NoLm));
    e.commit(Some(&ami()));
    assert!(!e.enter_predicting());

    // empty history (switch on, LM present)
    let (mut e, dir) = engine_with_lm(true);
    assert!(!e.enter_predicting());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn key_gate_claims_only_prediction_keys_while_predicting() {
    let (mut e, dir) = engine_with_lm(true);
    e.commit(Some(&ami()));
    e.enter_predicting();

    // navigation + dismiss always claimed (#132: Enter excluded — see below)
    for vk in [0x26, 0x28, 0x09, 0x21, 0x22, 0x1B] {
        assert!(e.is_key_needed(vk, '\0', false), "vk {vk:#x} claimed");
    }
    // #132: a passive strip (no navigation yet) releases Enter to the app
    assert!(
        !e.is_key_needed(0x0D, '\0', false),
        "vk 0x0d released while passive"
    );
    assert!(!e.manually_selected());
    // after navigation, Enter picks the selected row
    e.select_next();
    assert!(e.manually_selected());
    assert!(
        e.is_key_needed(0x0D, '\0', false),
        "vk 0x0d claimed after navigation"
    );
    // EVERY phonetic key is claimed and TYPES (dismiss + start a word):
    // digits type ১ classic, letters start the next word (never leak Latin).
    for vk in [0x30, 0x31, 0x32, 0x41, 0xBA] {
        assert!(e.is_key_needed(vk, '\0', false), "vk {vk:#x} claimed");
    }
    // non-word-starters pass: space, backspace, caret Left/Right
    for vk in [0x20, 0x08, 0x25, 0x27] {
        assert!(!e.is_key_needed(vk, '\0', false), "vk {vk:#x} released");
    }

    // and WITHOUT predicting the classic gate is untouched
    e.leave_predicting();
    assert!(e.is_key_needed(0x41, 'a', true));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn pick_inserts_word_space_and_chains_predictions() {
    let (mut e, dir) = engine_with_lm(true);
    e.commit(Some(&ami()));
    e.enter_predicting();

    let picked = e.pick_prediction(0).expect("row exists");
    assert_eq!(picked, format!("ভালো "), "word + trailing space");
    assert!(e.predicting(), "chained: stays in the Predicting state");
    assert_eq!(e.last_candidates(), ["আছি".to_string()], "re-predicted");
    assert_eq!(e.predict_next(3), vec!["আছি".to_string()]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn pick_out_of_range_is_inert() {
    let (mut e, dir) = engine_with_lm(true);
    e.commit(Some(&ami()));
    e.enter_predicting();
    assert!(e.pick_prediction(9).is_none());
    assert!(e.predicting());
    assert_eq!(e.last_candidates(), ["ভালো".to_string()]);
    // not predicting → always None (no stray insertion)
    e.leave_predicting();
    assert!(e.pick_prediction(0).is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn leave_clears_state_and_language_model_trait_still_compiles() {
    let (mut e, dir) = engine_with_lm(true);
    e.commit(Some(&ami()));
    e.enter_predicting();
    e.leave_predicting();
    assert!(!e.predicting());
    assert!(e.last_candidates().is_empty());
    assert_eq!(e.selected_index(), None);
    // LanguageModel import is load-bearing for the FstLm handle's trait
    // methods used via predict_next; keep the bound explicit.
    let _: &dyn LanguageModel = &NoLm;
    let _ = std::fs::remove_dir_all(&dir);
}

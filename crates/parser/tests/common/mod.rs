//! Shared test helpers for the classic-battery family.
//!
//! The #78 divergence: the standalone-এ route of the `a` search class is
//! removed (`a` never spells এ — the conversion maps `a` to আ/া and `e` to
//! এ), so the classic rows that matched ONLY through that route are no
//! longer offered. Both the battery gate (`classic_pipeline_battery.rs`) and
//! the LM comparison diagnostic (`classic_battery_lm_compare.rs`) compare
//! against the classic fixture, so both need the same removal set — it
//! lives here so the two cannot drift apart.
//!
//! The rows are REAL and stay in the committed DB (the #81 adjudication
//! ruled every audited row KEEP): classic's 5.7 report lists ভএল/ভএলও for
//! `bhalo`/`valo` and এমই for `ami`; we no longer offer them.
//!
//! Also the shared DB/LM fixtures: every integration test that needs the real
//! (gitignored) `data/Database.db3` or the build-time-fetched `data/lm` pack
//! uses the same path resolution and loud-skip guards from here.

// Each integration test crate links this module separately and uses only a
// subset of it, so unused items here are expected, not rot.
#![allow(dead_code, unused_macros)]

use std::path::{Path, PathBuf};

use avro_keyboard_parser::bangla::{B_BH, B_E, B_I, B_L, B_M, B_O};
use avro_keyboard_parser::lm::FstLm;
use avro_keyboard_parser::LanguageModel;

/// The classic rows the a-route removal takes out of a word's candidate list.
///
/// Both rows are LIVE in the committed DB — the a-route removal is what
/// drops them from ours:
///
/// - `ami` → এমই — the classic 5.7 report lists it.
/// - `bhalo`/`valo` → ভএল/ভএলও — classic offered ভএল at LD 1 and ভএলও as
///   its suffix expansion.
///
/// `abong` keeps এবং: that row is also the T1 autocorrect parse (the
/// autocorrect form, not a dictionary hit), so it stays in the list.
pub fn a_route_removed(word: &str) -> Vec<String> {
    let bhel = format!("{}{}{}", B_BH, B_E, B_L); // ভএল
    let bhel_o = format!("{}{}{}{}", B_BH, B_E, B_L, B_O); // ভএলও
    let emi = format!("{}{}{}", B_E, B_M, B_I); // এমই
    match word {
        "ami" => vec![emi],
        "bhalo" | "valo" => vec![bhel, bhel_o],
        _ => vec![],
    }
}

/// The classic fixture's expected list for `word`, minus the a-route rows.
pub fn expected_without_a_route(word: &str, expected: &[String]) -> Vec<String> {
    let removed = a_route_removed(word);
    expected
        .iter()
        .filter(|w| !removed.contains(w))
        .cloned()
        .collect()
}

/// Repo-relative data file (`crates/parser/tests` -> repo root).
pub fn repo_data(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../data/{name}"))
}

/// `data/Database.db3`, with a fallback for a stale test binary: one built in
/// a temp worktree that shared this repo's target dir bakes a dead manifest
/// path, so walk up from the running exe (`target/<profile>/deps` -> repo
/// root) when the baked path does not exist.
pub fn db_path() -> PathBuf {
    let baked = repo_data("Database.db3");
    if baked.exists() {
        return baked;
    }
    if let Ok(exe) = std::env::current_exe() {
        for dir in exe.ancestors() {
            let cand = dir.join("data/Database.db3");
            if cand.exists() {
                return cand;
            }
        }
    }
    baked
}

/// The real 150k-row DB is gitignored; clones carry a 0-byte placeholder.
pub fn real_db_available() -> bool {
    matches!(std::fs::metadata(db_path()), Ok(m) if m.len() > 0)
}

pub fn lm_dir() -> PathBuf {
    repo_data("lm")
}

/// The LM pack is MSI-build-time fetched only, so test/CI runners may never
/// see it; `FstLm::open` returns None (not an error) when the blobs are absent.
pub fn real_lm() -> Option<FstLm> {
    FstLm::open(&lm_dir())
}

/// Loud skip guard for tests that need the real DB (a silent pass on the
/// placeholder DB would hide a wrong expectation).
macro_rules! require_real_db {
    () => {
        if !$crate::common::real_db_available() {
            eprintln!(
                "SKIP: data/Database.db3 is missing/0-byte on this clone; \
                 this test needs the real DB"
            );
            return;
        }
    };
}

/// Loud skip guard for LM-ranking tests; expands to the opened `FstLm` so the
/// caller attaches exactly the handle that was probed instead of reopening it.
macro_rules! require_real_lm {
    () => {
        match $crate::common::real_lm() {
            Some(lm) => lm,
            None => {
                eprintln!("SKIP: no lm blobs at data/lm — this test needs them");
                return;
            }
        }
    };
}

/// Deterministic LM: the configured unigram score per word, 0 for anything
/// else, no bigrams and no successors.
pub struct TestLm {
    uni: Vec<(String, u32)>,
}

impl TestLm {
    pub fn new(uni: &[(&String, u32)]) -> Self {
        Self {
            uni: uni.iter().map(|(k, v)| ((*k).clone(), *v)).collect(),
        }
    }

    /// Scores `word` far above every other word.
    pub fn top(word: &str) -> Self {
        Self {
            uni: vec![(word.to_string(), 1_000_000)],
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

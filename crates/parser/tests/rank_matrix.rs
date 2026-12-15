//! #60 empirical rank matrix: 1000 typed words x 8 settings configs.
//!
//! SmartRank's group-aware ranking (#59/#60) must hold these invariants for
//! every input, not only the handful pinned in `lm_candidate_order.rs`:
//!
//! - I1 (smart on + LM): every dictionary row precedes every non-dictionary
//!   row, except the trailing raw-English row. Membership is a WordDb lookup
//!   over all 47 phoneme tables (canonicalized).
//! - I2 (smart on + LM): `selected_index == Some(0)`.
//! - I3 (smart off): the candidate list is byte-identical across every
//!   smart-off config (LM attached or not, autocorrect on or off) - those
//!   knobs must not move the classic list.
//! - I4 (smart on + LM): the set of rows equals the smart-off set (ranking
//!   must not drop or add rows).
//! - I5 (smart on + LM): inside each ranking group the LM unigram is
//!   non-increasing. Groups are reconstructed from the smart-off list: G1 is
//!   the classic pipeline rows (the smart-off list without the leading T1/T2
//!   and the trailing raw English), everything else is G2. The #47
//!   autocorrect pin (row 0 when T1 != T2 and the option is on) is exempt.
//!   Skipped when every row scores 0 (an all-zero LM cannot order).
//!
//! The word lists are committed fixture files under `tests/data/`; each line
//! is `typed<TAB>source`. They were extracted once from the committed
//! `data/Database.db3` by romanizing its Bengali rows with a fixed table and
//! keeping only the roman spellings whose engine conversion
//!   - equals the source dictionary row (`words_complete.txt`), or
//!   - is NOT a dictionary row but IS a proper prefix of one
//!     (`words_noncomplete.txt`).
//!
//! Typing Bengali text directly is pointless here: the phonetic search
//! buckets key on the first LATIN character, so a Bengali buffer never
//! reaches the dictionary. The test itself only reads the fixture lists.
//!
//! The LM arm uses the real pack (`data/lm`) when present, else a
//! deterministic hash LM, so the matrix runs everywhere and says which it
//! used in the summary.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Instant;

use avro_keyboard_parser::bangla::canonicalize_bengali;
use avro_keyboard_parser::database::PHONEME_TABLES;
use avro_keyboard_parser::{
    Autocorrect, Engine, EngineOptions, LanguageModel, PhoneticMode, WordDb,
};

#[macro_use]
mod common;

const COMPLETE: &str = include_str!("data/words_complete.txt");
const NONCOMPLETE: &str = include_str!("data/words_noncomplete.txt");

/// Deterministic stand-in for the LM pack: a stable non-zero unigram per
/// string, no bigrams/successors. Used only when `data/lm` is absent.
struct HashLm;

fn hash_score(w: &str) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    for b in w.bytes() {
        h ^= u32::from(b);
        h = h.wrapping_mul(0x0100_0193);
    }
    1 + h % 5000
}

impl LanguageModel for HashLm {
    fn unigram(&self, w: &str) -> u32 {
        hash_score(w)
    }
    fn bigram(&self, _p: &str, _w: &str) -> u32 {
        0
    }
    fn successors(&self, _c: &[&str], _k: usize) -> Vec<String> {
        Vec::new()
    }
}

struct Cfg {
    smart: bool,
    lm: bool,
    autocorrect: bool,
    name: &'static str,
}

const CONFIGS: [Cfg; 8] = [
    // SmartRank off - the classic reference family.
    Cfg {
        smart: false,
        lm: false,
        autocorrect: false,
        name: "smart=off lm=none ac=off",
    },
    Cfg {
        smart: false,
        lm: false,
        autocorrect: true,
        name: "smart=off lm=none ac=on",
    },
    Cfg {
        smart: false,
        lm: true,
        autocorrect: false,
        name: "smart=off lm=attached ac=off",
    },
    Cfg {
        smart: false,
        lm: true,
        autocorrect: true,
        name: "smart=off lm=attached ac=on",
    },
    // SmartRank on.
    Cfg {
        smart: true,
        lm: false,
        autocorrect: false,
        name: "smart=on lm=none ac=off",
    },
    Cfg {
        smart: true,
        lm: false,
        autocorrect: true,
        name: "smart=on lm=none ac=on",
    },
    Cfg {
        smart: true,
        lm: true,
        autocorrect: false,
        name: "smart=on lm=attached ac=off",
    },
    Cfg {
        smart: true,
        lm: true,
        autocorrect: true,
        name: "smart=on lm=attached ac=on",
    },
];

fn engine(cfg: &Cfg, lm: Option<&Arc<dyn LanguageModel>>) -> Engine {
    let mut e = Engine::new(EngineOptions {
        phonetic_mode: PhoneticMode::Dict,
        smart_rank: cfg.smart,
        autocorrect: cfg.autocorrect,
        ..Default::default()
    });
    e.attach_db(WordDb::open(&common::db_path()).expect("open Database.db3"));
    e.with_autocorrect(Autocorrect::load(&common::repo_data("autodict.dct")));
    if cfg.lm {
        e.attach_lm(Arc::clone(lm.expect("LM arm without an LM")));
    }
    e
}

fn corpus() -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (block, complete) in [(COMPLETE, true), (NONCOMPLETE, false)] {
        for line in block.lines() {
            let mut it = line.split('\t');
            let typed = it.next().unwrap_or("");
            let source = it.next().unwrap_or("");
            if typed.is_empty() {
                continue;
            }
            let tag = if complete { "complete" } else { "noncomplete" };
            out.push((typed.to_string(), format!("{tag}:{source}")));
        }
    }
    out
}

struct Violation {
    inv: &'static str,
    word: String,
    cfg: &'static str,
    list: Vec<String>,
    note: String,
}

fn record(
    viols: &mut Vec<Violation>,
    inv: &'static str,
    word: &str,
    cfg: &'static str,
    list: &[String],
) {
    viols.push(Violation {
        inv,
        word: word.to_string(),
        cfg,
        list: list.to_vec(),
        note: String::new(),
    });
}

#[test]
fn rank_matrix_invariants() {
    require_real_db!();
    let started = Instant::now();

    // Dictionary membership: the canonicalized rows of all 47 tables.
    let db = WordDb::open(&common::db_path()).expect("open Database.db3");
    let mut dict: HashSet<String> = HashSet::new();
    for t in PHONEME_TABLES {
        for w in db.words_cached(t).iter() {
            dict.insert(w.clone());
        }
    }
    let is_dict = |row: &str| dict.contains(&canonicalize_bengali(row));

    let (lm, lm_name): (Arc<dyn LanguageModel>, &'static str) = match common::real_lm() {
        Some(real) => (Arc::new(real), "real FstLm (data/lm)"),
        None => (Arc::new(HashLm), "deterministic HashLm (no data/lm)"),
    };
    let lm = Some(lm);

    let words = corpus();
    let mut engines: Vec<Engine> = CONFIGS.iter().map(|c| engine(c, lm.as_ref())).collect();
    let mut viols: Vec<Violation> = Vec::new();
    let mut runs = 0usize;
    let mut i5_skipped = 0usize;

    for (typed, _source) in &words {
        let mut lists: Vec<Vec<String>> = Vec::with_capacity(CONFIGS.len());
        let mut sels: Vec<Option<usize>> = Vec::with_capacity(CONFIGS.len());
        for e in engines.iter_mut() {
            e.reset();
            for c in typed.chars() {
                e.translate(c);
            }
            lists.push(e.last_candidates().to_vec());
            sels.push(e.selected_index());
            runs += 1;
        }

        // T1/T2 exactly as compose() computes them (autocorrect on / off).
        let t1 = engines[1].convert(typed);
        let t2 = engines[0].convert(typed);
        let pin = t1 != t2; // ac=on arm only; the ac=off arm never pins

        // I3: every smart-off config must reproduce the classic list.
        let classic = &lists[0];
        for i in 1..4 {
            if &lists[i] != classic {
                record(&mut viols, "I3", typed, CONFIGS[i].name, &lists[i]);
            }
        }

        // Classic rows = smart-off list without leading T1/T2 and trailing
        // raw English: the engine's G1 partition reconstructed.
        let mut g1: HashSet<String> = HashSet::new();
        {
            let mut base = classic.clone();
            base.pop(); // raw English
            if base.first() == Some(&t1) {
                base.remove(0);
            }
            if t2 != t1 && base.first() == Some(&t2) {
                base.remove(0);
            }
            g1.extend(base);
        }

        for (ci, cfg) in CONFIGS.iter().enumerate() {
            if !(cfg.smart && cfg.lm) {
                continue;
            }
            let list = &lists[ci];
            let english = &list[list.len() - 1];

            // I1: all dictionary rows before all non-dictionary rows.
            let mut seen_non_dict: Option<(String, u32)> = None;
            for row in &list[..list.len() - 1] {
                if is_dict(row) {
                    if let Some((prev, prev_score)) = &seen_non_dict {
                        let s = lm.as_ref().unwrap().unigram(row);
                        viols.push(Violation {
                            inv: "I1",
                            word: typed.clone(),
                            cfg: cfg.name,
                            list: list.clone(),
                            note: format!(
                                "non-dict `{prev}` (uni={prev_score}, {}) precedes dict `{row}` (uni={s}, {}){}{}",
                                if g1.contains(prev) { "G1" } else { "G2" },
                                if g1.contains(row) { "G1" } else { "G2" },
                                if *prev_score == s { " - score TIE" } else { " - STRICT inversion" },
                                if pin && cfg.autocorrect { " - PINNED ROW 0" } else { "" }
                            ),
                        });
                        break;
                    }
                } else {
                    seen_non_dict = Some((row.clone(), lm.as_ref().unwrap().unigram(row)));
                }
            }

            // I2: row 0 is the default selection.
            if sels[ci] != Some(0) {
                record(&mut viols, "I2", typed, cfg.name, list);
            }

            // I4: same row set as the smart-off list (same autocorrect arm).
            let base = &lists[if cfg.autocorrect { 1 } else { 0 }];
            let a: HashSet<&String> = list.iter().filter(|r| *r != english).collect();
            let b: HashSet<&String> = base.iter().filter(|r| *r != english).collect();
            if a != b {
                record(&mut viols, "I4", typed, cfg.name, list);
            }

            // I5: LM-descending inside each group.
            let scores: Vec<u32> = list
                .iter()
                .map(|r| lm.as_ref().unwrap().unigram(r))
                .collect();
            if scores.iter().all(|s| *s == 0) {
                i5_skipped += 1;
            } else {
                let exempt = usize::from(pin && cfg.autocorrect);
                let mut last: [Option<(u32, usize)>; 2] = [None, None];
                let mut bad = false;
                for (pos, row) in list.iter().enumerate() {
                    if pos == list.len() - 1 || pos < exempt {
                        continue;
                    }
                    let g = usize::from(!g1.contains(row));
                    let s = scores[pos];
                    if let Some((prev, _)) = last[g] {
                        if s > prev {
                            bad = true;
                            break;
                        }
                    }
                    last[g] = Some((s, pos));
                }
                if bad {
                    record(&mut viols, "I5", typed, cfg.name, list);
                }
            }
        }
    }

    let elapsed = started.elapsed();
    let counts = |inv: &str| viols.iter().filter(|v| v.inv == inv).count();
    let mut md = String::new();
    md.push_str("# Rank matrix summary (#60)\n\n");
    md.push_str(&format!(
        "- words: {} (500 complete + 500 non-complete)\n",
        words.len()
    ));
    md.push_str(&format!(
        "- configs: {} (smart_rank x LM x autocorrect)\n",
        CONFIGS.len()
    ));
    md.push_str(&format!("- word x config runs: {runs}\n"));
    md.push_str(&format!("- LM arm: {lm_name}\n"));
    md.push_str(&format!("- runtime: {:.2}s\n", elapsed.as_secs_f64()));
    md.push_str(&format!("- I5 skipped (all-zero list): {i5_skipped}\n\n"));
    md.push_str("| invariant | violations |\n|---|---|\n");
    for inv in ["I1", "I2", "I3", "I4", "I5"] {
        md.push_str(&format!("| {inv} | {} |\n", counts(inv)));
    }
    for inv in ["I1", "I2", "I3", "I4", "I5"] {
        md.push_str(&format!("\n## {inv} - {} violations\n\n", counts(inv)));
        for v in viols.iter().filter(|v| v.inv == inv).take(10) {
            md.push_str(&format!(
                "- `{}` @ `{}`: {:?}{}{}\n",
                v.word,
                v.cfg,
                v.list,
                if v.note.is_empty() { "" } else { "\n    - " },
                v.note
            ));
        }
    }
    if counts("I1") > 0 {
        let i1: Vec<&Violation> = viols.iter().filter(|v| v.inv == "I1").collect();
        let cat = |g2_before: bool, tie: bool| {
            i1.iter()
                .filter(|v| {
                    v.note.contains("G2) precedes dict") == g2_before
                        && v.note.contains("score TIE") == tie
                })
                .count()
        };
        md.push_str(&format!(
            "\nI1 breakdown (`non-dict` row group -> dict row group): \
             G1->G1 tie={}, G1->G1 strict={}, G2->G1 tie={}, G2->G1 strict={}\n\
             \nGroup is reconstructed from the smart-off list: a T1/T2 row that is \
             itself a classic row is dropped from the classic list, so a `G2` label \
             can mean \"not distinguishable from outside\", not a real G2.\n",
            cat(false, true),
            cat(false, false),
            cat(true, true),
            cat(true, false)
        ));
    }
    let out =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.tmp/rank-matrix-summary.md");
    if let Some(dir) = out.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(&out, &md);
    println!("{md}");
    println!("summary written to {}", out.display());
    for v in viols
        .iter()
        .filter(|v| v.inv == "I1" && v.note.contains("G2) precedes dict"))
    {
        println!("G2CASE `{}` @ {}: {}", v.word, v.cfg, v.note);
    }

    let total = viols.len();
    let mut detail = String::new();
    for v in viols.iter().take(10) {
        detail.push_str(&format!(
            "{} `{}` @ {}: {:?} ({})\n",
            v.inv, v.word, v.cfg, v.list, v.note
        ));
    }
    assert_eq!(
        total,
        0,
        "rank matrix violations: I1={} I2={} I3={} I4={} I5={}\n{}",
        counts("I1"),
        counts("I2"),
        counts("I3"),
        counts("I4"),
        counts("I5"),
        detail
    );
}

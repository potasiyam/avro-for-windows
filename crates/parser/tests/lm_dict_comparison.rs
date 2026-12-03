//! Dict vs SmartRank side-by-side: fresh Bangla words typed as real sentence
//! flow (word → commit → next), comparing candidate lists AND per-word cost
//! on the real Database.db3 + LM blobs. Both engines attach the bundled
//! autodict.dct (the shipped config — §engine-quirks). Run:
//! cargo test -p avro-keyboard-parser --test lm_dict_comparison --release -- --ignored --nocapture

use std::time::Instant;

use avro_keyboard_parser::lm::FstLm;
use avro_keyboard_parser::{Autocorrect, Engine, EngineOptions, PhoneticMode, WordDb};

fn repo_data(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../data/{name}"))
}

/// Sentences of NEW words (the bhalo case is already covered elsewhere).
/// Typed as continuous flow so the bigram history builds like real typing.
const SENTENCES: &[&str] = &[
    "amar sonar bangla",
    "ami tomake bhalobashi",
    "bangladesh amader matribhasha",
];

/// Isolated words (typed after reset — no context, unigram ranking only).
const SINGLE_WORDS: &[&str] = &[
    "kotha",
    "sundor",
    "dhonnobad",
    "shohor",
    "chobi",
    "jani",
    "hobe",
    "korbo",
    "mane",
    "ashche",
];

/// Type one word and return (final output, candidates snapshot).
fn type_word(e: &mut Engine, word: &str) -> (String, Vec<String>) {
    let mut out = String::new();
    for ch in word.chars() {
        out = e.translate(ch);
    }
    (out, e.last_candidates().to_vec())
}

/// Time `iters` typed occurrences of `word` on a warm engine (the chars only —
/// the commit bookkeeping is excluded; the user feels the keystroke cost).
fn time_word(e: &mut Engine, word: &str, iters: u32) -> (f64, f64) {
    // Warmup: caches, mmap pages.
    for ch in word.chars() {
        e.translate(ch);
    }
    e.commit(None);
    let mut total = std::time::Duration::ZERO;
    let mut worst = std::time::Duration::ZERO;
    for _ in 0..iters {
        let t = Instant::now();
        for ch in word.chars() {
            e.translate(ch);
        }
        let d = t.elapsed();
        e.commit(None);
        total += d;
        if d > worst {
            worst = d;
        }
    }
    (
        total.as_micros() as f64 / f64::from(iters),
        worst.as_micros() as f64,
    )
}

#[test]
#[ignore = "comparison: run with --release --ignored --nocapture; needs data/Database.db3 + data/lm"]
fn dict_vs_lm_comparison() {
    // Fail fast on missing payloads (each engine below reopens its own
    // connection — WordDb is the shared bucket cache).
    let _db = WordDb::open(&repo_data("Database.db3")).expect("open Database.db3");
    let auto = Autocorrect::load(&repo_data("autodict.dct"));
    assert!(
        !auto.is_empty(),
        "autodict.dct missing/empty under data/ — the shipped service always runs with it"
    );
    let lm = FstLm::open(&repo_data("lm")).expect("LM blobs under data/lm (build first)");
    let lm = std::sync::Arc::new(lm);

    let mut dict = Engine::new(EngineOptions {
        phonetic_mode: PhoneticMode::Dict,
        ..Default::default()
    });
    dict.attach_db(WordDb::open(&repo_data("Database.db3")).expect("db"));
    dict.with_autocorrect(Autocorrect::load(&repo_data("autodict.dct")));

    let mut smart = Engine::new(EngineOptions {
        phonetic_mode: PhoneticMode::Dict,
        smart_rank: true,
        ..Default::default()
    });
    smart.attach_db(WordDb::open(&repo_data("Database.db3")).expect("db"));
    smart.with_autocorrect(Autocorrect::load(&repo_data("autodict.dct")));
    smart.attach_lm(lm.clone());

    let mut rows: Vec<(String, Vec<String>, Vec<String>)> = Vec::new();

    println!("=== 1. Candidate ordering (top-5, sentence flow with context) ===");
    for sentence in SENTENCES {
        println!("-- \"{sentence}\" --");
        dict.reset();
        smart.reset();
        for word in sentence.split_whitespace() {
            let (d_out, d_c) = type_word(&mut dict, word);
            dict.commit(Some(&d_out));
            let (s_out, s_c) = type_word(&mut smart, word);
            smart.commit(Some(&s_out));
            let mark = if d_out == s_out {
                ""
            } else {
                "  <-- top-1 differs"
            };
            println!("  {word:<14} dict: {d_out:<20} lm: {s_out:<20}{mark}");
            rows.push((word.to_string(), d_c, s_c));
        }
    }

    println!("-- isolated (no context) --");
    for word in SINGLE_WORDS {
        dict.reset();
        smart.reset();
        let (d_out, d_c) = type_word(&mut dict, word);
        let (s_out, s_c) = type_word(&mut smart, word);
        let mark = if d_out == s_out {
            ""
        } else {
            "  <-- top-1 differs"
        };
        println!("  {word:<14} dict: {d_out:<20} lm: {s_out:<20}{mark}");
        rows.push((word.to_string(), d_c, s_c));
    }

    println!("\n=== 2. Full lists where the order changed ===");
    let mut changed = 0usize;
    for (word, d_c, s_c) in &rows {
        if d_c != s_c {
            changed += 1;
            println!("  {word}:");
            println!("    dict: {}", fmt5(d_c));
            println!("    lm:   {}", fmt5(s_c));
        }
    }
    println!("  ({changed}/{} words ordered differently)", rows.len());

    println!("\n=== 3. Speed (typed cost per word, warm engine, 30 iters) ===");
    println!(
        "  {:<14} {:>12} {:>12} {:>10}",
        "word", "dict µs", "lm µs", "overhead"
    );
    let (mut d_total, mut s_total, mut n_words) = (0.0f64, 0.0f64, 0u32);
    let mut check = Engine::new(EngineOptions {
        phonetic_mode: PhoneticMode::Dict,
        ..Default::default()
    });
    check.attach_db(WordDb::open(&repo_data("Database.db3")).expect("db"));
    check.with_autocorrect(Autocorrect::load(&repo_data("autodict.dct")));
    let mut check_smart = Engine::new(EngineOptions {
        phonetic_mode: PhoneticMode::Dict,
        smart_rank: true,
        ..Default::default()
    });
    check_smart.attach_db(WordDb::open(&repo_data("Database.db3")).expect("db"));
    check_smart.with_autocorrect(Autocorrect::load(&repo_data("autodict.dct")));
    check_smart.attach_lm(lm);

    let mut all: Vec<&str> = SENTENCES
        .iter()
        .flat_map(|s| s.split_whitespace())
        .chain(SINGLE_WORDS.iter().copied())
        .collect();
    all.sort_unstable();
    all.dedup();
    for word in &all {
        check.reset();
        let (d_avg, d_worst) = time_word(&mut check, word, 30);
        check_smart.reset();
        let (s_avg, s_worst) = time_word(&mut check_smart, word, 30);
        let pct = if d_avg > 0.0 {
            (s_avg / d_avg - 1.0) * 100.0
        } else {
            0.0
        };
        println!(
            "  {word:<14} {d_avg:>7.1} (w{d_worst:>6.0}) {s_avg:>7.1} (w{s_worst:>6.0}) {pct:>+9.1}%"
        );
        d_total += d_avg;
        s_total += s_avg;
        n_words += 1;
    }
    if n_words > 0 {
        let (d, s) = (d_total / f64::from(n_words), s_total / f64::from(n_words));
        println!(
            "  TOTAL avg/word: dict {d:.1} µs, lm {s:.1} µs ({:+.1}%)",
            (s / d - 1.0) * 100.0
        );
        let d_ks = d / 5.0; // ~5 keys/word — per-keystroke feel
        let s_ks = s / 5.0;
        println!("  ~per-keystroke: dict {d_ks:.1} µs, lm {s_ks:.1} µs (frame budget 16 667 µs)");
        assert!(
            s < 16_667.0,
            "SmartRank per-word cost {s:.1} µs would be user-visible"
        );
    }
}

fn fmt5(list: &[String]) -> String {
    let heads: Vec<String> = list.iter().take(5).cloned().collect();
    format!("[{}]", heads.join(", "))
}

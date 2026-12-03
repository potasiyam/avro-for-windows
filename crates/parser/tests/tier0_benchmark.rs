//! Tier 0 benchmark: the per-keystroke scan path and the SmartRank rank
//! stage on the real Database.db3 + data/lm blobs. G3 budget: each added
//! stage ≤ the scan half; whole parser path < 1 ms worst.
//! Run: cargo test -p avro-keyboard-parser --test tier0_benchmark --release -- --ignored --nocapture

use std::time::Instant;

use sha2::{Digest, Sha256};

use avro_keyboard_parser::bangla::{B_AA, B_IKAR, B_M};
use avro_keyboard_parser::database::WordDb;
use avro_keyboard_parser::engine::smartrank_rank;
use avro_keyboard_parser::lm::{FstLm, LanguageModel};
use avro_keyboard_parser::phonetic_search::{fuzzy_and_search, regex_and_search};
use avro_keyboard_parser::regexbuilder::english_to_regex;
use avro_keyboard_parser::{Engine, EngineOptions, PhoneticMode};
use regex::Regex;

const DB: &str = concat!(env!("CARGO_MANIFEST_DIR"), "\\..\\..\\data\\Database.db3");
const LM_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "\\..\\..\\data\\lm");

fn time_n<F: FnMut()>(label: &str, iters: u32, mut f: F) {
    // Warmup (page in DB, populate bucket caches).
    f();
    let mut total = std::time::Duration::ZERO;
    let mut worst = std::time::Duration::ZERO;
    for _ in 0..iters {
        let t = Instant::now();
        f();
        let d = t.elapsed();
        total += d;
        if d > worst {
            worst = d;
        }
    }
    let avg_us = total.as_micros() as f64 / f64::from(iters);
    let worst_us = worst.as_micros();
    println!("  {label:<28} avg {avg_us:>8.1} µs   worst {worst_us:>6} µs   ({iters} iters)");
}

#[test]
#[ignore = "benchmark: run with --release --ignored --nocapture; needs data/Database.db3"]
fn tier0_benchmark() {
    let db = WordDb::open(std::path::Path::new(DB)).expect("open Database.db3");
    println!("DB: {DB}");

    // Pattern-build cost alone (Regex::new dominates here — see report).
    let inputs = ["a", "ar", "ark", "arko", "amikeno", "arkoupd"];
    for input in inputs {
        time_n(&format!("english_to_regex({input:?})"), 50, || {
            let _ = english_to_regex(input);
        });
    }

    // Full per-keystroke path (pattern + Regex::new + scan + sort/dedup).
    // Lengths 1..8 per the report's request, first chars a / r / k.
    let words = [
        "a",
        "ar",
        "ark",
        "arko",
        "amikeno",
        "arkoupd",
        "arkoupdd",
        "arkoupddk",
    ];
    for w in words {
        let first = w.chars().next().unwrap();
        time_n(&format!("regex_and_search({w:?})"), 20, || {
            let _ = regex_and_search(w, &db);
        });
        let _ = first;
    }
}

#[test]
#[ignore = "split benchmark: run with --release --ignored --nocapture; needs data/Database.db3"]
fn tier0_benchmark_split() {
    // Stage A step 1: compile vs scan vs collect vs sort split, on the two
    // extreme bucket sets ('a' = 7 tables, 'k' = 2 tables).
    let db = WordDb::open(std::path::Path::new(DB)).expect("open Database.db3");
    let inputs = ["a", "arko"];

    use avro_keyboard_parser::database::PHONEME_TABLES;
    use avro_keyboard_parser::phonetic_search::BUCKETS;

    for input in inputs {
        let first = input.chars().next().unwrap().to_ascii_lowercase();
        let pattern = english_to_regex(input).expect("pattern");
        let full = format!("^{pattern}$");

        println!("== input {input:?} ==");
        time_n("  1. pattern build (english_to_regex)", 200, || {
            let _ = english_to_regex(input);
        });

        let mut re_slots: Vec<Option<Regex>> = Vec::new();
        time_n("  2. Regex::new (per-call compile)", 200, || {
            let _ = Regex::new(&full);
        });
        // Build one regex for the later stages (compile-once scenario).
        let re = Regex::new(&full).unwrap();
        let _ = &mut re_slots;

        // Scan only (no collect): count matches over activated tables.
        let activated: Vec<&(&str, &str)> =
            BUCKETS.iter().filter(|(_, a)| a.contains(first)).collect();
        time_n("  3. scan only (is_match, no collect)", 50, || {
            for (table, _) in &activated {
                for word in db.words_cached(table).iter() {
                    let _ = re.is_match(word);
                }
            }
        });

        // Scan + collect (clone hits).
        let mut hits: Vec<String> = Vec::new();
        time_n("  4. scan + collect (clone)", 50, || {
            hits.clear();
            for (table, _) in &activated {
                for word in db.words_cached(table).iter() {
                    if re.is_match(word) {
                        hits.push(word.clone());
                    }
                }
            }
        });

        // Sort + dedup only (on the pre-collected hits).
        time_n("  5. sort + dedup", 50, || {
            let mut v = hits.clone();
            v.sort();
            v.dedup();
        });

        let _ = PHONEME_TABLES;
        let _ = &re_slots;
        println!("     hits: {}", hits.len());
    }
}

#[test]
#[ignore = "G3 benchmark: run with --release --ignored --nocapture; needs data/Database.db3 AND data/lm blobs"]
fn tier0_smartrank_benchmark() {
    let lm_dir = std::path::Path::new(LM_DIR);
    let lm = FstLm::open(lm_dir).expect("open LM blobs — G3 must run on the real data/lm");
    let db = WordDb::open(std::path::Path::new(DB)).expect("open Database.db3");
    println!("DB: {DB}");
    println!("LM: {}", lm_dir.display());

    // Blob provenance (audit Defect 3): sizes + SHA-256, so the numbers in
    // the report are reproducible against known bytes.
    for name in ["unigram.fst", "bigram.fst", "succ.fst"] {
        let bytes = std::fs::read(lm_dir.join(name)).expect("blob file");
        let hash = Sha256::digest(&bytes);
        println!(
            "  {name:<12} {:>10} bytes  sha256 {:02x}",
            bytes.len(),
            hash
        );
    }

    // The realistic committed context for the bigram term: আমি.
    let prev = format!("{B_AA}{B_M}{B_IKAR}");

    // Stage costs. The rank stage scores |scan results| candidates, so its
    // size varies with the input's bucket set; |n| is printed per row.
    // G3 pass: rank ≤ the scan half; scan+rank worst < 1 ms.
    println!("== stage costs (scan = current path, rank = SmartRank) ==");
    let inputs = ["a", "ar", "ark", "arko", "amikeno", "arkoupd"];
    for input in inputs {
        let results = regex_and_search(input, &db);
        let n = results.len();
        time_n(&format!("scan only  ({input:?}, {n:>4} rows)"), 20, || {
            let _ = regex_and_search(input, &db);
        });
        time_n(&format!("rank only  ({input:?}, {n:>4} rows)"), 200, || {
            let _ = smartrank_rank(&lm, Some(&prev), 1.0, results.clone());
        });
        time_n(&format!("scan+rank  ({input:?})"), 20, || {
            let r = regex_and_search(input, &db);
            let _ = smartrank_rank(&lm, Some(&prev), 1.0, r);
        });
    }

    // Informational: the successors range-scan the prediction sits on.
    time_n("successors(আমি, 8)  [P3 primitive]", 500, || {
        let _ = lm.successors(std::slice::from_ref(&prev.as_str()), 8);
    });

    // Rank scales linearly with the candidate count; classic lists stay short
    // but fuzzier stages grow them — pin the cost with a 1000-row stress row.
    use avro_keyboard_parser::phonetic_search::BUCKETS;
    let (table, _) = BUCKETS[0];
    let stress: Vec<String> = db.words_cached(table).iter().take(1000).cloned().collect();
    println!(
        "== rank stress ({} rows from bucket {table:?}) ==",
        stress.len()
    );
    time_n(&format!("rank only  ({} rows)", stress.len()), 200, || {
        let _ = smartrank_rank(&lm, Some(&prev), 1.0, stress.clone());
    });

    // Fuzzy stage cost (zero-match path; parked — G2 reach missed the
    // bar). Kept measurable for resumption.
    let parser = avro_keyboard_parser::PhoneticParser::avro();
    let t2_typo = parser.convert("bhaloq");
    time_n("fuzzy scan (\"bhaloq\", d<=2)", 20, || {
        let _ = fuzzy_and_search(&t2_typo, "bhaloq", &db, 2);
    });

    // Fresh-look generator (Norvig edit-1 over Latin + noisy-channel
    // rank): the async worker's payload. ~295 variants × exact scan.
    use avro_keyboard_parser::phonetic_search::{variants_and_search, DEFAULT_ALPHABET};
    time_n("variants+search (\"bhlo\", edit-1, ranked)", 5, || {
        let _ = variants_and_search("bhlo", &db, Some(&lm), DEFAULT_ALPHABET, 300);
    });

    // Whole-engine per-keystroke cost, switch off vs on: every prefix is a
    // fresh buffer length (fresh regex compile) — the real typing profile.
    println!("== whole engine, per keystroke (word \"bhalobashi\") ==");
    for smart in [false, true] {
        let mut e = Engine::new(EngineOptions {
            phonetic_mode: PhoneticMode::Dict,
            smart_rank: smart,
            ..Default::default()
        });
        e.attach_db(WordDb::open(std::path::Path::new(DB)).expect("db"));
        e.attach_lm(std::sync::Arc::new(FstLm::open(lm_dir).expect("lm")));
        e.commit(Some(&prev));
        let word = "bhalobashi";
        for ch in word.chars() {
            let _ = e.translate(ch); // warmup
        }
        e.reset();
        e.commit(Some(&prev));
        let (mut total, mut worst, mut n) =
            (std::time::Duration::ZERO, std::time::Duration::ZERO, 0u32);
        for ch in word.chars() {
            let t = Instant::now();
            let _ = e.translate(ch);
            let d = t.elapsed();
            total += d;
            if d > worst {
                worst = d;
            }
            n += 1;
        }
        let avg_us = total.as_micros() as f64 / f64::from(n);
        println!(
            "  engine smart={:<5} avg {avg_us:>8.1} µs   worst {} µs   ({n} keystrokes)",
            if smart { "on" } else { "off" },
            worst.as_micros()
        );
    }
}

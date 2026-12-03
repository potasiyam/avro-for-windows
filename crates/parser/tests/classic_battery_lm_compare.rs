//! Diagnostic: the battery's 18 golden words through (a) the classic DICT
//! engine and (b) SmartRank (unigram-only — typed after reset, no bigram
//! context), side by side. Read-only; the battery remains the classic gate.
//! Run: cargo test -p avro-keyboard-parser --test classic_battery_lm_compare --release -- --ignored --nocapture

use std::path::{Path, PathBuf};
use std::sync::Arc;

use avro_keyboard_parser::bangla::canonicalize_bengali;
use avro_keyboard_parser::{
    Autocorrect, Engine, EngineOptions, FstLm, LanguageModel, PhoneticMode, WordDb,
};

mod common;
use common::expected_without_a_route;

fn repo_data(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../data/{name}"))
}

/// (word, classic-verified 5.7 list) straight from the battery fixture.
fn parse_cases(text: &str) -> Vec<(String, Vec<String>)> {
    let mut cases = Vec::new();
    let mut word = String::new();
    for line in text.lines() {
        if let Some(w) = line.strip_prefix("WORD: ") {
            word = w.trim().to_string();
        } else if line.starts_with("  5.7 list") {
            let v = line.split_once(':').expect("5.7 list line").1;
            let items: Vec<String> = v
                .split(" [")
                .next()
                .unwrap_or(v)
                .split('|')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            cases.push((word.clone(), items));
        }
    }
    cases
}

fn type_word(e: &mut Engine, word: &str) -> String {
    e.reset();
    let mut out = String::new();
    for ch in word.chars() {
        out = e.translate(ch);
    }
    out
}

#[test]
#[ignore = "diagnostic: run with --release --ignored --nocapture; needs data/ + data/lm"]
fn classic_battery_words_classic_vs_smartrank() {
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/classic_report_56_57.txt");
    let text = std::fs::read_to_string(&fixture)
        .unwrap_or_else(|e| panic!("read fixture {}: {e}", fixture.display()));
    let cases = parse_cases(&text);
    assert_eq!(cases.len(), 18, "fixture parse drift");

    let lm = Arc::new(FstLm::open(&repo_data("lm")).expect("LM blobs under data/lm (build first)"));

    let mut classic = Engine::new(EngineOptions {
        phonetic_mode: PhoneticMode::Dict,
        ..Default::default()
    });
    classic.attach_db(WordDb::open(&repo_data("Database.db3")).expect("db"));
    classic.with_autocorrect(Autocorrect::load(&repo_data("autodict.dct")));

    let mut smart = Engine::new(EngineOptions {
        phonetic_mode: PhoneticMode::Dict,
        smart_rank: true,
        ..Default::default()
    });
    smart.attach_db(WordDb::open(&repo_data("Database.db3")).expect("db"));
    smart.with_autocorrect(Autocorrect::load(&repo_data("autodict.dct")));
    smart.attach_lm(lm.clone());

    let mut flips: Vec<String> = Vec::new();
    let mut reordered: Vec<String> = Vec::new();

    println!(
        "{:<12} {:<14} {:<14} {}",
        "WORD", "classic commit", "smart commit", "note"
    );
    for (word, expected) in &cases {
        let c_out = type_word(&mut classic, word);
        let s_out = type_word(&mut smart, word);
        let canon = |items: &[String]| -> Vec<String> {
            items.iter().map(|s| canonicalize_bengali(s)).collect()
        };
        let c_list = canon(classic.last_candidates());
        let s_list = canon(smart.last_candidates());

        // The classic engine must still reproduce the battery's verified
        // multiset + anchors — never exact tie order (§known-divergence).
        //
        // #78: the classic fixture still lists the a-route rows (ভএল/ভএলও
        // for bhalo/valo, এমই for ami) — that is classic's ground truth.
        // We no longer offer them (the `a` search class cannot spell এ),
        // so they are removed from the expectation here.
        let expected = canon(expected);
        let expected = expected_without_a_route(word, &expected);
        let (mut a, mut x) = (c_list.clone(), expected.clone());
        a.sort();
        x.sort();
        assert_eq!(
            a, x,
            "classic engine no longer matches the verified battery multiset for {word}"
        );
        assert_eq!(
            c_list.first(),
            expected.first(),
            "T1 anchor drifted for {word}"
        );
        assert_eq!(
            c_list.last(),
            expected.last(),
            "English-row anchor drifted for {word}"
        );

        let note = if c_out != s_out {
            flips.push(word.clone());
            format!(
                "<-- FLIP (unigram classic={:?} vs smart={:?})",
                lm.unigram(&c_out),
                lm.unigram(&s_out)
            )
        } else if c_list != s_list {
            reordered.push(word.clone());
            "<-- reordered (same commit)".to_string()
        } else {
            String::new()
        };
        println!("{:<12} {:<14} {:<14} {}", word, c_out, s_out, note);
        if !c_list.is_empty() {
            println!("   classic: {}", c_list.join(" | "));
            if c_list != s_list {
                println!("   smart  : {}", s_list.join(" | "));
            }
        }
    }

    println!(
        "\nSUMMARY: 18 words — {} top-1 flips, {} order-only changes, {} identical",
        flips.len(),
        reordered.len(),
        18 - flips.len() - reordered.len()
    );
    if !flips.is_empty() {
        println!("flips: {}", flips.join(", "));
    }
}

/// A/B isolating the bigram term: BOTH arms are SmartRank (score =
/// ln(uni+1) + β·ln(bi+1)); the "unigram-only" arm types after reset
/// (prev = None), the "with prev" arm commits the context word first.
/// The printed weights show whether context reinforces or overrides.
#[test]
#[ignore = "diagnostic: run with --release --ignored --nocapture; needs data/ + data/lm"]
fn context_demo_previous_word_bigram() {
    let lm = Arc::new(FstLm::open(&repo_data("lm")).expect("LM blobs under data/lm"));

    let mut uni_only = Engine::new(EngineOptions {
        phonetic_mode: PhoneticMode::Dict,
        smart_rank: true,
        ..Default::default()
    });
    uni_only.attach_db(WordDb::open(&repo_data("Database.db3")).expect("db"));
    uni_only.with_autocorrect(Autocorrect::load(&repo_data("autodict.dct")));
    // Unigram-only arm still needs the LM (else smart_rank skips entirely);
    // type_word's reset makes prev = None, so the bigram term is ln(0+1) = 0.
    uni_only.attach_lm(lm.clone());

    let mut flow = Engine::new(EngineOptions {
        phonetic_mode: PhoneticMode::Dict,
        smart_rank: true,
        ..Default::default()
    });
    flow.attach_db(WordDb::open(&repo_data("Database.db3")).expect("db"));
    flow.with_autocorrect(Autocorrect::load(&repo_data("autodict.dct")));
    flow.attach_lm(lm.clone());

    const PAIRS: &[(&str, &str)] = &[
        ("ami", "valo"),        // আমি ভালো — "I am fine"
        ("ami", "bhalobashi"),  // আমি ভালোবাসি
        ("tumi", "bhalobashi"), // bigram pruned from the blob (0/0)
        ("amar", "shobar"),     // sparse-bigram honesty check
        ("se", "tar"),          // তার/তাঁর — the G1 romanization ambiguity
    ];
    for (ctx, word) in PAIRS {
        let uni_out = type_word(&mut uni_only, word); // reset per word: prev = None
        flow.reset();
        let mut ctx_out = String::new();
        for ch in ctx.chars() {
            ctx_out = flow.translate(ch);
        }
        flow.commit(Some(&ctx_out)); // feeds the bigram history
        let mut flow_out = String::new();
        for ch in word.chars() {
            flow_out = flow.translate(ch);
        }
        println!(
            "{ctx} {word}: unigram-only -> {uni_out} | with prev -> {flow_out}{}",
            if uni_out != flow_out {
                "  <-- CONTEXT OVERRIDE"
            } else {
                ""
            }
        );
        println!(
            "   unigram {uni_out}={} {flow_out}={}; bigram({ctx_out}, ·): {} / {}",
            lm.unigram(&uni_out),
            lm.unigram(&flow_out),
            lm.bigram(&ctx_out, &uni_out),
            lm.bigram(&ctx_out, &flow_out)
        );
    }
}

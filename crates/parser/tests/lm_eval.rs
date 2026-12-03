//! G0 eval harness: next-word top-3 hit rate of `successors` over held-out
//! text. The first run SETS the G0 bar; later changes must not regress it.
//! Needs built blobs + held-out text:
//! AVRO_LM_DIR=data/lm AVRO_LM_EVAL=eval.txt cargo test -p avro-keyboard-parser --test lm_eval -- --ignored --nocapture

use avro_keyboard_parser::bangla::canonicalize_bengali;
use avro_keyboard_parser::lm::{FstLm, LanguageModel};

/// Mirror of tools/build_lm's tokenizer — keep the two in sync.
fn tokens(line: &str) -> Vec<String> {
    line.split(|c: char| {
        !(('\u{0980}'..='\u{09FF}').contains(&c) || c == '\u{200C}' || c == '\u{200D}')
    })
    .filter(|t| !t.is_empty())
    .map(canonicalize_bengali)
    .filter(|t| !t.is_empty())
    .collect()
}

#[test]
#[ignore = "needs AVRO_LM_DIR (blob dir) and AVRO_LM_EVAL (held-out text)"]
fn g0_next_word_top3_hit_rate() {
    let dir = std::path::PathBuf::from(std::env::var("AVRO_LM_DIR").expect("AVRO_LM_DIR not set"));
    let eval_path =
        std::path::PathBuf::from(std::env::var("AVRO_LM_EVAL").expect("AVRO_LM_EVAL not set"));
    let lm = FstLm::open(&dir).unwrap_or_else(|| {
        panic!(
            "LM blobs not found under {} — cargo test runs from crates/parser, \
             so pass an ABSOLUTE path in AVRO_LM_DIR",
            dir.display()
        )
    });
    let eval = std::fs::read_to_string(&eval_path).expect("eval text unreadable");

    let (mut hits, mut total) = (0u64, 0u64);
    for line in eval.lines() {
        let ts = tokens(line);
        for pair in ts.windows(2) {
            total += 1;
            if lm.successors(&[&pair[0]], 3).iter().any(|p| p == &pair[1]) {
                hits += 1;
            }
        }
    }
    let rate = if total == 0 {
        0.0
    } else {
        hits as f64 / total as f64 * 100.0
    };
    println!("G0 next-word top-3 hit rate: {hits}/{total} = {rate:.1}%");
    assert!(
        total >= 1000,
        "eval text too small for a meaningful G0 ({total} bigrams)"
    );
}

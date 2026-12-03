//! G1 eval (the SmartRank quality bar): top-1 COMMIT accuracy against
//! held-out real text — dict arm (classic pipeline + bundled autodict.dct)
//! vs SmartRank arm (FstLm blobs). Words the romanizer can't list at all
//! are skipped for both arms; history commits the TARGET word so the
//! context stays error-free.
//! Run: cargo test -p avro-keyboard-parser --test lm_commit_accuracy --release -- --ignored --nocapture

use avro_keyboard_parser::bangla::canonicalize_bengali;
use avro_keyboard_parser::lm::FstLm;
use avro_keyboard_parser::{Autocorrect, Engine, EngineOptions, PhoneticMode, WordDb};
use sha2::{Digest, Sha256};

/// Eval provenance: blob identity + corpus size printed every run, so a
/// recorded percentage is reproducible against known bytes and word count.
fn print_provenance(lm_dir: &std::path::Path, eval_words_total: usize, max_words: usize) {
    for name in ["unigram.fst", "bigram.fst", "succ.fst"] {
        let p = lm_dir.join(name);
        match std::fs::read(&p) {
            Ok(bytes) => {
                let hash = Sha256::digest(&bytes);
                println!(
                    "  blob {name:<12} {:>10} bytes  sha256 {:02x}",
                    bytes.len(),
                    hash
                );
            }
            Err(_) => println!("  blob {name:<12} MISSING at {}", p.display()),
        }
    }
    println!("  eval corpus words: {eval_words_total}; cap AVRO_LM_N={max_words}");
}

fn repo_path(rel: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../{rel}"))
}

/// Mirror of tools/build_lm's tokenizer — keep the three in sync.
fn tokens(line: &str) -> Vec<String> {
    line.split(|c: char| {
        !(('\u{0980}'..='\u{09FF}').contains(&c) || c == '\u{200C}' || c == '\u{200D}')
    })
    .filter(|t| !t.is_empty())
    .map(canonicalize_bengali)
    .filter(|t| !t.is_empty())
    .collect()
}

/// Bangla word -> Avro notation, mirroring the autodict.dct value style
/// (o = word-initial অ, capitals = kar forms, y = য়, z = য). Imperfect
/// romanizations fail the listability gate and are skipped for both arms.
fn romanize(w: &str) -> String {
    let ch: Vec<char> = w.chars().collect();
    let mut out = String::new();
    for (i, &c) in ch.iter().enumerate() {
        match c {
            '\u{0985}' => out.push('o'),       // অ
            '\u{0986}' => out.push('a'),       // আ
            '\u{0987}' => out.push('i'),       // ই
            '\u{0988}' => out.push('I'),       // ঈ
            '\u{0989}' => out.push('u'),       // উ
            '\u{098A}' => out.push('U'),       // ঊ
            '\u{098B}' => out.push_str("rri"), // ঋ
            '\u{098F}' => out.push('e'),       // এ
            '\u{0990}' => out.push_str("oi"),  // ঐ
            '\u{0993}' => out.push('O'),       // ও
            '\u{0994}' => out.push_str("ou"),  // ঔ
            '\u{0995}' => out.push('k'),       // ক
            '\u{0996}' => out.push_str("kh"),
            '\u{0997}' => out.push('g'), // গ
            '\u{0998}' => out.push_str("gh"),
            '\u{0999}' => out.push_str("ng"),              // ঙ
            '\u{099A}' | '\u{099B}' => out.push_str("ch"), // চ ছ
            '\u{099C}' => out.push('j'),                   // জ
            '\u{099D}' => out.push_str("jh"),              // ঝ
            '\u{099F}' => out.push('T'),                   // ট
            '\u{09A0}' => out.push_str("Th"),
            '\u{09A1}' => out.push('D'), // ড
            '\u{09A2}' => out.push_str("Dh"),
            '\u{09A3}' => out.push('N'), // ণ
            '\u{09A4}' => out.push('t'), // ত
            '\u{09A5}' => out.push_str("th"),
            '\u{09A6}' => out.push('d'), // দ
            '\u{09A7}' => out.push_str("dh"),
            '\u{09A8}' => out.push('n'), // ন
            '\u{09AA}' => out.push('p'), // প
            '\u{09AB}' => out.push_str("ph"),
            '\u{09AC}' => out.push('b'), // ব
            '\u{09AD}' => out.push_str("bh"),
            '\u{09AE}' => out.push('m'), // ম
            '\u{09AF}' => out.push('z'), // য
            '\u{09B0}' => {
                if ch.get(i + 1) == Some(&'\u{09CD}') {
                    out.push_str("rr"); // reph; hasanta consumed by the arm below
                } else {
                    out.push('r');
                }
            }
            '\u{09B2}' => out.push('l'),                   // ল
            '\u{09B6}' | '\u{09B7}' => out.push_str("sh"), // শ ষ
            '\u{09B8}' => out.push('s'),                   // স
            '\u{09B9}' => out.push('h'),                   // হ
            '\u{09DC}' => out.push('r'),                   // ড় (matches the r group)
            '\u{09DD}' => out.push_str("Rh"),              // ঢ়
            '\u{09DF}' => out.push('y'),                   // য়
            '\u{09CE}' => out.push('t'),                   // ৎ
            '\u{09BE}' => out.push('a'),                   // া
            '\u{09BF}' => out.push('i'),                   // ি
            '\u{09C0}' => out.push('I'),                   // ী
            '\u{09C1}' => out.push('u'),                   // ু
            '\u{09C2}' => out.push('U'),                   // ূ
            '\u{09C3}' => out.push_str("ri"),              // ৃ
            '\u{09C7}' => out.push('e'),                   // ে
            '\u{09C8}' => out.push_str("oi"),              // ৈ
            '\u{09CB}' => out.push('O'),                   // ো
            '\u{09CC}' => out.push_str("ou"),              // ৌ
            '\u{0982}' => out.push('n'),                   // ং — the n group matches anusvara
            '\u{0981}' | '\u{0983}' | '\u{09BC}' | '\u{09CD}' | '\u{200C}' | '\u{200D}' => {}
            _ => {}
        }
    }
    out
}

#[test]
#[ignore = "G1 eval: run with --release --ignored --nocapture; needs data/Database.db3, data/autodict.dct, data/lm, data/lm-src/eval.txt"]
fn g1_commit_accuracy() {
    let eval_path = repo_path("data/lm-src/eval.txt");
    let text = match std::fs::read_to_string(&eval_path) {
        Ok(t) => t,
        Err(_) => {
            eprintln!(
                "SKIP: held-out eval text missing at {}",
                eval_path.display()
            );
            return;
        }
    };
    let max_words: usize = std::env::var("AVRO_LM_N")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(3000);

    let db_path = repo_path("data/Database.db3");
    let auto = Autocorrect::load(&repo_path("data/autodict.dct"));
    let lm_dir = repo_path("data/lm");
    let lm = match FstLm::open(&lm_dir) {
        Some(l) => l,
        None => {
            eprintln!("SKIP: LM blobs missing at {}", lm_dir.display());
            return;
        }
    };

    let build = |smart_rank: bool, bigram_w: f32, lm: Option<std::sync::Arc<FstLm>>| {
        let mut e = Engine::new(EngineOptions {
            phonetic_mode: PhoneticMode::Dict,
            smart_rank,
            lm_bigram_weight: bigram_w,
            ..Default::default()
        });
        e.attach_db(WordDb::open(&db_path).expect("db"));
        e.with_autocorrect(Autocorrect::load(&repo_path("data/autodict.dct")));
        if let Some(l) = lm {
            e.attach_lm(l);
        }
        e
    };
    let lm = std::sync::Arc::new(lm);
    let mut dict = build(false, 1.0, None);
    let mut smart = build(true, 1.0, Some(lm.clone()));
    let mut smart2 = build(true, 2.0, Some(lm));
    drop(auto);

    let eval_words_total = text.lines().map(tokens).map(|ts| ts.len()).sum::<usize>();
    println!("G1 commit accuracy over held-out text");
    print_provenance(&repo_path("data/lm"), eval_words_total, max_words);

    let mut typed = 0usize;
    let (mut dict_hit, mut smart_hit, mut smart2_hit) = (0usize, 0usize, 0usize);
    let (mut dict_top3, mut smart_top3, mut smart2_top3) = (0usize, 0usize, 0usize);
    let mut gated_out = 0usize;
    let mut same_list = 0usize;
    let mut misses: Vec<(String, String, String, String)> = Vec::new();

    'lines: for line in text.lines() {
        let ts = tokens(line);
        if ts.is_empty() {
            continue;
        }
        dict.reset();
        smart.reset();
        for word in ts {
            let roman = romanize(&word);
            if roman.is_empty() || roman.chars().count() > 18 {
                continue;
            }
            let d_out = type_word(&mut dict, &roman);
            let d_c = dict.last_candidates().to_vec();
            let s_out = type_word(&mut smart, &roman);
            let s_c = smart.last_candidates().to_vec();
            let s2_out = type_word(&mut smart2, &roman);
            let s2_c = smart2.last_candidates().to_vec();
            // Assume the user ends up with the intended word (corrects by
            // hand when needed) — context stays error-free.
            dict.commit(Some(&word));
            smart.commit(Some(&word));
            smart2.commit(Some(&word));

            if !d_c.iter().any(|c| *c == word) {
                gated_out += 1;
                continue; // not listable at all — skip for both arms
            }
            typed += 1;
            if d_out == word {
                dict_hit += 1;
            }
            if s_out == word {
                smart_hit += 1;
            }
            if s2_out == word {
                smart2_hit += 1;
            }
            if d_c.iter().take(3).any(|c| *c == word) {
                dict_top3 += 1;
            }
            if s_c.iter().take(3).any(|c| *c == word) {
                smart_top3 += 1;
            }
            if s2_c.iter().take(3).any(|c| *c == word) {
                smart2_top3 += 1;
            }
            if d_c == s_c {
                same_list += 1;
            }
            if d_out != word && s_out != word && misses.len() < 15 {
                misses.push((word.clone(), roman, d_out, s_out));
            }
            if typed >= max_words {
                break 'lines;
            }
        }
    }

    let pct = |n: usize| -> f64 { n as f64 / typed.max(1) as f64 * 100.0 };
    println!("G1 commit accuracy over held-out text");
    println!("  words evaluated : {typed} (listability-gate skipped: {gated_out})");
    println!("  dict  top-1     : {dict_hit} ({:.2}%)", pct(dict_hit));
    println!(
        "  smart top-1     : {smart_hit} ({:.2}%)  [beta=1]",
        pct(smart_hit)
    );
    println!(
        "  smart top-1 b2  : {smart2_hit} ({:.2}%)  [beta=2]",
        pct(smart2_hit)
    );
    println!(
        "  delta top-1     : {:+.2} pts (beta=1), {:+.2} pts (beta=2)",
        pct(smart_hit) - pct(dict_hit),
        pct(smart2_hit) - pct(dict_hit)
    );
    println!("  dict  top-3     : {dict_top3} ({:.2}%)", pct(dict_top3));
    println!(
        "  smart top-3     : {smart_top3} ({:.2}%), b2 {smart2_top3} ({:.2}%)",
        pct(smart_top3),
        pct(smart2_top3)
    );
    println!(
        "  identical lists : {same_list}/{typed} ({:.1}%)",
        pct(same_list)
    );
    println!("  sample joint misses (word / roman / dict-> / smart->):");
    for (w, r, d, s) in &misses {
        println!("    {w} / {r} / {d} / {s}");
    }
}

fn type_word(e: &mut Engine, word: &str) -> String {
    let mut out = String::new();
    for ch in word.chars() {
        out = e.translate(ch);
    }
    out
}

/// G2 fuzzy-reach gate: inject ONE synthetic typo per corpus word (delete /
/// substitute / transpose), require the intended word within the fuzzy
/// scan's bounded distance. Bar ≥50% or fuzzy is dropped (synthetic typos
/// are an upper bound on the real mistyping distribution).
#[test]
#[ignore = "G2 eval: run with --release --ignored --nocapture; needs data/Database.db3 + data/lm-src/eval.txt"]
fn g2_fuzzy_reach() {
    use avro_keyboard_parser::phonetic_search::fuzzy_and_search;
    use avro_keyboard_parser::PhoneticParser;

    let text = match std::fs::read_to_string(&repo_path("data/lm-src/eval.txt")) {
        Ok(t) => t,
        Err(_) => {
            eprintln!("SKIP: held-out eval text missing");
            return;
        }
    };
    let max_words: usize = std::env::var("AVRO_G2_N")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1000);
    let db = WordDb::open(&repo_path("data/Database.db3")).expect("db");
    // T2-equivalent converter: Avro parser, no autocorrect dictionary.
    let parser = PhoneticParser::avro();

    let sub_at = |i: usize| ['a', 'i', 'o', 'k', 's', 't', 'n', 'b', 'r', 'l'][i % 10];

    let mut tried = 0usize;
    let mut reached = 0usize;
    let mut first_char_changed = 0usize;
    let mut skipped = 0usize;
    let mut miss_samples: Vec<(String, String)> = Vec::new();

    for line in text.lines() {
        for word in tokens(line) {
            if tried >= max_words {
                break;
            }
            let roman = romanize(&word);
            let n = roman.chars().count();
            if n < 3 {
                skipped += 1;
                continue;
            }
            // Deterministic single-error injection, cycling mode+position.
            let mode = tried % 3;
            let pos = tried % n;
            let chars: Vec<char> = roman.chars().collect();
            let typo_chars: Vec<char> = match mode {
                0 => chars
                    .iter()
                    .enumerate()
                    .filter(|(j, _)| *j != pos)
                    .map(|(_, c)| *c)
                    .collect(),
                1 => chars
                    .iter()
                    .enumerate()
                    .map(|(j, c)| if j == pos { sub_at(pos) } else { *c })
                    .collect(),
                _ => {
                    if pos + 1 >= n {
                        chars.clone()
                    } else {
                        let mut c = chars.clone();
                        c.swap(pos, pos + 1);
                        c
                    }
                }
            };
            let typo: String = typo_chars.into_iter().collect();
            if typo == roman {
                skipped += 1;
                continue;
            }
            let first_changed = typo.chars().next() != roman.chars().next();
            if first_changed {
                first_char_changed += 1;
            }
            let t2 = parser.convert(&typo);
            let max_dist = if typo.chars().count() > 4 { 2 } else { 1 };
            // Listability gate (same spirit as G1): words the EXACT spelling
            // cannot list are romanizer/OOV artifacts, not fuzzy's job.
            let intended_exact =
                avro_keyboard_parser::phonetic_search::regex_and_search(&roman, &db);
            if !intended_exact.iter().any(|w| *w == word) {
                skipped += 1;
                continue;
            }
            let rows = fuzzy_and_search(&t2, &typo, &db, max_dist);
            tried += 1;
            if rows.iter().any(|(_, w)| *w == word) {
                reached += 1;
            } else if miss_samples.len() < 12 && !first_changed {
                miss_samples.push((word.clone(), typo));
            }
        }
    }

    let pct = reached as f64 / tried.max(1) as f64 * 100.0;
    println!("G2 fuzzy reach (synthetic single-error typos)");
    println!("  blob provenance + corpus count: see G1 header above");
    println!("  typos tried: {tried} (skipped short: {skipped}, first-char changed: {first_char_changed} — out of fuzzy scope)");
    println!("  intended word within reach: {reached} ({pct:.2}%)  [plan bar: >= 50%]");
    println!("  in-scope miss samples (word / typo):");
    for (w, t) in &miss_samples {
        println!("    {w} / {t}");
    }
}

//! Fuzzy-on-miss (`FuzzyMatch`): when the exact regex search finds
//! NOTHING, dictionary rows within a bounded Levenshtein distance of the
//! typed word's Bangla (T2) are offered; off = classic zero-match stays
//! zero. Needs the real Database.db3 (loud skips on clones, §placeholder-db).

use avro_keyboard_parser::phonetic_search::{fuzzy_and_search, regex_and_search};
use avro_keyboard_parser::{Engine, EngineOptions, PhoneticMode, WordDb};

fn db_path() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/Database.db3")
}

fn real_db_available() -> bool {
    matches!(std::fs::metadata(db_path()), Ok(m) if m.len() > 0)
}

/// Loud skip guard (a silent pass on the placeholder DB would hide a wrong
/// expectation — several tests pass vacuously against an empty dict).
macro_rules! require_real_db {
    () => {
        if !real_db_available() {
            eprintln!(
                "SKIP: data/Database.db3 is missing/0-byte on this clone; \
                 fuzzy dict-path test needs the real gitignored DB"
            );
            return;
        }
    };
}

fn engine(fuzzy: bool) -> Engine {
    let mut e = Engine::new(EngineOptions {
        phonetic_mode: PhoneticMode::Dict,
        fuzzy_match: fuzzy,
        ..Default::default()
    });
    e.attach_db(WordDb::open(&db_path()).expect("real db"));
    e
}

fn typed(e: &mut Engine, word: &str) -> Vec<String> {
    for c in word.chars() {
        e.translate(c);
    }
    e.last_candidates().to_vec()
}

#[test]
#[ignore = "diagnostic: run with --ignored --nocapture"]
fn probe_zero_match_typos() {
    require_real_db!();
    let db = WordDb::open(&db_path()).expect("real db");
    for t in [
        "bhaloq", "bhalow", "bhaloe", "bhalor", "bhalot", "bhaloy", "bhalop", "bhaloz", "bxhalo",
        "bhzalo", "bhalzo", "bhaloa", "bhaloi", "bhalou", "bhalos",
    ] {
        let exact = regex_and_search(t, &db);
        let t2 = avro_keyboard_parser::PhoneticParser::avro().convert(t);
        let fz = fuzzy_and_search(&t2, t, &db, 2);
        println!("{t:>8} exact={} fuzzy={} t2={t2}", exact.len(), fz.len());
    }
}

/// The chosen typo must genuinely produce ZERO exact candidates — otherwise
/// the fuzzy hook never fires and the test proves nothing.
#[test]
fn precondition_typo_has_zero_exact_candidates() {
    require_real_db!();
    let db = WordDb::open(&db_path()).expect("real db");
    assert!(
        regex_and_search("bhaloq", &db).is_empty(),
        "precondition: 'bhaloq' must exact-match nothing"
    );
}

#[test]
fn zero_match_gains_fuzzy_rows_when_on() {
    require_real_db!();
    let mut e = engine(true);
    let list = typed(&mut e, "bhaloq");
    // The intended word — what the CORRECT spelling converts to — must be
    // reachable in the typo's candidate list.
    let intended = e.convert("bhalo");
    assert!(
        list.iter().any(|c| *c == intended),
        "intended {intended} must appear in {list:?}"
    );
    assert!(list.len() > 2, "fuzzy added rows beyond [t1, english]");
}

#[test]
fn fuzzy_off_zero_match_stays_zero() {
    require_real_db!();
    let mut e = engine(false);
    let list = typed(&mut e, "bhaloq");
    // Classic zero-match: exactly [t1, raw english] — no dictionary rows.
    assert_eq!(list.len(), 2, "off = classic zero-match, got {list:?}");
}

#[test]
fn exact_match_never_runs_fuzzy() {
    require_real_db!();
    // "bhalo" has exact candidates; the fuzzy path must not fire (its rows
    // would CHANGE the classic set). Compare full lists on vs off.
    let on_list = typed(&mut engine(true), "bhalo");
    let off_list = typed(&mut engine(false), "bhalo");
    assert_eq!(on_list, off_list, "exact path is set-identical");
    assert!(on_list.len() > 2, "sanity: bhalo has candidates");
}

#[test]
fn distance_cap_shields_garbage() {
    require_real_db!();
    let db = WordDb::open(&db_path()).expect("real db");
    // far-from-everything junk must return nothing even at distance 2
    assert!(
        fuzzy_and_search("ঝ্ঞ্যঝ্ঞ্যো", "kzzzz", &db, 2).is_empty(),
        "garbage stays empty"
    );
}

#[test]
fn bounded_levenshtein_metric_semantics() {
    use avro_keyboard_parser::phonetic_search::bounded_levenshtein;
    // plain substitutions
    assert_eq!(bounded_levenshtein("abc", "axc", 1), Some(1));
    // transposition costs ONE (OSA)
    assert_eq!(bounded_levenshtein("pcah", "pach", 1), Some(1));
    assert_eq!(bounded_levenshtein("abc", "acb", 1), Some(1));
    // early exit: provably over bound
    assert_eq!(bounded_levenshtein("abcdef", "xyz", 1), None);
    // phoneme classes: s↔শ/ষ/স and n↔ং substitutions are free
    assert_eq!(bounded_levenshtein("\u{09B8}", "\u{09B6}", 0), Some(0));
    assert_eq!(bounded_levenshtein("ন", "\u{0982}", 0), Some(0));
    // unrelated chars are not
    assert_eq!(bounded_levenshtein("ক", "খ", 1), Some(1));
}

/// Noisy-channel v1: with an LM, higher corpus count sorts first (hermetic
/// temp blobs; doubles as the surfacing proof of the variants generator).
#[test]
fn variants_ranking_prefers_corpus_common_words() {
    require_real_db!();
    use avro_keyboard_parser::phonetic_search::{variants_and_search, DEFAULT_ALPHABET};
    use avro_keyboard_parser::FstLm;
    use fst::{MapBuilder, SetBuilder};
    use std::path::Path;

    let dir = std::env::temp_dir().join(format!("avro-fuzzy-rank-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut ub = MapBuilder::memory();
    let mut uni: Vec<(&str, u64)> = vec![("ভাল", 90), ("ভালো", 50)];
    uni.sort();
    for (w, c) in &uni {
        ub.insert(*w, *c).unwrap();
    }
    std::fs::write(dir.join("unigram.fst"), ub.into_inner().unwrap()).unwrap();
    std::fs::write(
        dir.join("bigram.fst"),
        MapBuilder::memory().into_inner().unwrap(),
    )
    .unwrap();
    std::fs::write(
        dir.join("succ.fst"),
        SetBuilder::memory().into_inner().unwrap(),
    )
    .unwrap();
    let lm = FstLm::open(&dir).unwrap();

    let db = WordDb::open(&db_path()).expect("real db");
    let bhalo = "ভালো".to_string();
    let bhal = "ভাল".to_string();
    let rows = variants_and_search("bhlo", &db, Some(&lm), DEFAULT_ALPHABET, 300);
    let i_lo = rows.iter().position(|c| *c == bhal).expect("ভাল present");
    let i_lo_o = rows.iter().position(|c| *c == bhalo).expect("ভালো present");
    assert!(
        i_lo < i_lo_o,
        "higher count (ভাল=90) must rank above (ভালো=50)"
    );
    let _ = Path::new(&dir).join("unigram.fst"); // keep Path import used
    let _ = std::fs::remove_dir_all(&dir);
}

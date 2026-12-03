//! Integration goldens for the Tier-0 candidate pipeline over the REAL
//! `data/Database.db3`: dictionary matches probed from the real DB, candidate
//! ORDER hand-derived from the ported rules — where not airtight, selection +
//! membership are pinned instead of exact sequence. Read-only (`../../data`).

use avro_keyboard_parser::database::WordDb;
use avro_keyboard_parser::{Autocorrect, Engine, EngineOptions, PhoneticMode};

fn db_path() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/Database.db3")
}

/// The real 150k-row DB is gitignored; clones carry a 0-byte placeholder.
fn real_db_available() -> bool {
    matches!(std::fs::metadata(db_path()), Ok(m) if m.len() > 0)
}

fn real_db() -> WordDb {
    WordDb::open(&db_path()).expect("repo data/Database.db3 must exist for integration goldens")
}

/// Loud skip guard for the real-DB goldens (a silent pass would hide a
/// wrong expectation): a missing or garbage DB must SKIP loudly, never pass.
macro_rules! require_real_db {
    () => {
        if !real_db_available() {
            eprintln!(
                "SKIP: data/Database.db3 is missing/0-byte on this clone; \
                 golden needs the real gitignored DB"
            );
            return;
        }
    };
}

fn dict_engine() -> Engine {
    let mut e = Engine::new(EngineOptions {
        phonetic_mode: PhoneticMode::Dict,
        ..Default::default()
    });
    e.attach_db(real_db());
    e
}

fn type_word(e: &mut Engine, word: &str) -> String {
    let mut out = String::new();
    for ch in word.chars() {
        out = e.translate(ch);
    }
    out
}

/// A "dict mode" harness must attach the bundled autodict.dct — the
/// autocorrect form (T1) commits over the whole dictionary list whenever
/// T1≠T2 ("sonar" is the regression case). §engine-quirks.
#[test]
fn sonar_autocorrect_form_beats_dict_like_classic() {
    require_real_db!();
    let ac_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/autodict.dct");
    if !ac_path.exists() {
        eprintln!(
            "SKIP: data/autodict.dct is missing on this clone; golden needs the \
             gitignored autocorrect payload"
        );
        return;
    }
    let mut e = dict_engine();
    e.with_autocorrect(Autocorrect::load(&ac_path));
    use avro_keyboard_parser::bangla::{B_AAKAR, B_N, B_NN, B_OKAR, B_R, B_S, B_SH};
    // T1 = সোনার ≠ T2 = সনার (silent o), autocorrect ON → T1 wins. Display
    // list: T1, T2, dict items minus {T1, T2} (stem splices), raw English last.
    assert_eq!(
        type_word(&mut e, "sonar"),
        format!("{B_S}{B_OKAR}{B_N}{B_AAKAR}{B_R}")
    );
    let expected = vec![
        format!("{B_S}{B_OKAR}{B_N}{B_AAKAR}{B_R}"), // সোনার — T1, committed
        format!("{B_S}{B_N}{B_AAKAR}{B_R}"),         // সনার — T2
        format!("{B_SH}{B_OKAR}{B_N}{B_AAKAR}{B_R}"), // শোনার — splice, LD 2
        format!("{B_SH}{B_OKAR}{B_NN}{B_AAKAR}{B_R}"), // শোণার — splice, LD 3 (স→শ+ো insert+ন→ণ)
        "sonar".to_string(),                         // raw English, always last
    ];
    assert_eq!(e.last_candidates(), &expected);
}

#[test]
fn ami_dict_golden() {
    require_real_db!();
    let mut e = dict_engine();
    assert_eq!(type_word(&mut e, "ami").as_str(), "আমি");
    // Direct search returns only আমি; AddSuffix splices the cached "am" stems
    // with Suffix 'i' → ই. আমি = T1 is excluded from the display list; this
    // IS what classic's preview window shows.
    //
    // #78: এমই is gone — it reached the list through the cached "am" stem
    // (the row এম matched `am` only via the standalone-এ route of the `a`
    // class), and that route no longer exists. The row itself stays in the
    // dictionary and stays reachable as `emi`.
    let expected = vec![
        "আমি".to_string(), // T1 (char conversion) — committed
        "আমই".to_string(), // suffix splice, LD 1
        "ami".to_string(), // raw English, always last
    ];
    assert_eq!(e.last_candidates(), &expected);
}

#[test]
fn kar_dict_golden_full_list() {
    require_real_db!();
    use avro_keyboard_parser::bangla::{B_AAKAR, B_CHANDRA, B_HASANTA, B_K, B_R, B_RR, B_Z};
    let mut e = dict_engine();
    assert_eq!(type_word(&mut e, "kar").as_str(), "কার");
    // Probed search + suffix ক্যার; after codepoint sort + stable LD sort vs
    // T2=কার: কাড় (LD 1, substitution) precedes কাঁড় (LD 2), the LD-2 pair
    // keeps codepoint order; কার = T1 excluded. Constants because the DB
    // stores PRECOMPOSED ড় (§bangla-nfc).
    let expected = vec![
        format!("{B_K}{B_AAKAR}{B_R}"),                 // কার — T1, committed
        format!("{B_K}{B_AAKAR}{B_CHANDRA}{B_R}"),      // কাঁর — dict, LD 1
        format!("{B_K}{B_AAKAR}{B_RR}"),                // কাড় — dict, LD 1
        format!("{B_K}{B_AAKAR}{B_CHANDRA}{B_RR}"),     // কাঁড় — dict, LD 2
        format!("{B_K}{B_HASANTA}{B_Z}{B_AAKAR}{B_R}"), // ক্যার — suffix, LD 2
        "kar".to_string(),                              // raw English, last
    ];
    assert_eq!(e.last_candidates(), &expected);
}

#[test]
fn bhalo_dict_order_pins_our_tie_break_and_documents_divergence() {
    // "bhalo" LD-1 TIE group: classic's order is VCL quicksort noise over
    // locale collation — documented divergence, ours is the pinned stable
    // byte order (§known-divergence). Also pins smallO fall-through:
    // T1("bhalo") = ভাল (Delphi's T1 identical).
    //
    // #78: the standalone-এ route of the `a` class is removed — the `a`
    // class no longer admits a bare এ, because the conversion layer never
    // spells এ from `a` (`a` ⇒ আ/া; `e` ⇒ এ). ভএল IS still in the
    // committed DB (it is a real word — a medieval spelling of হলো), so
    // for THIS word the route removal is what keeps it out of the list:
    // classic's bucket offered it at LD 1, we no longer do.
    require_real_db!();
    use avro_keyboard_parser::bangla::{B_AAKAR, B_B, B_BH, B_E, B_H, B_L, B_O, B_OKAR, B_Y};
    let mut e = dict_engine();
    let bhal = format!("{B_BH}{B_AAKAR}{B_L}");
    let bhalo = format!("{bhal}{B_OKAR}");
    let bhalo_o = format!("{bhal}{B_O}"); // suffix splice 'o' => ও
    let bhoal = format!("{B_BH}{B_Y}{B_AAKAR}{B_L}");
    let bohal = format!("{B_B}{B_H}{B_AAKAR}{B_L}");
    let bhe_l = format!("{B_BH}{B_E}{B_L}"); // ভএল — the a-route row
    assert_eq!(type_word(&mut e, "bhalo").as_str(), bhal);
    let expected = vec![
        bhal.clone(),            // ভাল — T1, committed (smallO fall-through)
        bhalo_o.clone(),         // ভালও — suffix splice, LD 1 (insertion)
        bhalo.clone(),           // ভালো — dict, LD 1
        bhoal.clone(),           // ভয়াল — dict, LD 2
        bohal.clone(),           // বহাল — dict, LD 2
        format!("{bhoal}{B_O}"), // ভয়ালও — suffix splice, LD 2
        format!("{bohal}{B_O}"), // বহালও — suffix splice, LD 2
        "bhalo".to_string(),     // raw English, always last
    ];
    assert_eq!(e.last_candidates(), &expected);
    // The a-route row must not surface for an `a`-typed input.
    assert!(
        !e.last_candidates().contains(&bhe_l),
        "ভএল must not be offered for `bhalo` (a-route removed): {:?}",
        e.last_candidates()
    );
}

#[test]
fn bhaier_suffix_golden() {
    require_real_db!();
    use avro_keyboard_parser::bangla::B_Y;
    let mut e = dict_engine();
    // Direct search for "bhaier" is empty (probed); the candidates come from
    // cached "bhai" stems spliced with 'er' → ের (vowel-final + kar-initial
    // → য় inserted).
    assert_eq!(type_word(&mut e, "bhaier").as_str(), format!("ভাই{B_Y}ের"));
    assert!(e.last_candidates().contains(&format!("বহাই{B_Y}ের")));
    assert_eq!(e.last_candidates().last().unwrap(), "bhaier");
}

#[test]
fn abduloo_suffix_and_tie_break_golden() {
    require_real_db!();
    // Probed: char = আব্দুলু; suffix 'o' → ও splices onto both search hits;
    // LD tie at 1 → stable order puts আব্দুল (deletion) before আব্দুলও
    // (substitution). আব্দুলও IS produced — it just isn't the default.
    let mut e = dict_engine();
    assert_eq!(type_word(&mut e, "abduloo").as_str(), "আব্দুল");
    let expected = vec![
        "আব্দুলু".to_string(),    // T1 (char conversion)
        "আব্দুল".to_string(),    // dict, LD 1 (deletion) — committed default
        "আব্দুলও".to_string(),   // suffix splice, LD 1 (substitution)
        "আবদুল".to_string(),    // dict variant, LD 2
        "আবদুলও".to_string(),   // suffix splice on the variant
        "abduloo".to_string(), // raw English, always last
    ];
    assert_eq!(e.last_candidates(), &expected);
}

#[test]
fn kaar_has_no_dict_match_char_fallback() {
    require_real_db!();
    let mut e = dict_engine();
    // Double vowel: first a → া, second a → full আ (vowel after kar), r → র.
    // No dictionary word matches, so DICT falls back to T1.
    assert_eq!(type_word(&mut e, "kaar").as_str(), "কাআর");
}

#[test]
fn leading_dot_pads_with_dari() {
    require_real_db!();
    use avro_keyboard_parser::bangla::B_DARI;
    let mut e = dict_engine();
    // CutText strips the leading '.', PadResults converts it via the parser
    // (dot → dāri) and wraps the dictionary word.
    assert_eq!(type_word(&mut e, ".ami").as_str(), format!("{B_DARI}আমি"));
    assert!(e.last_candidates().contains(&format!("{B_DARI}আমি")));
}

#[test]
fn typed_prefixes_stay_consistent() {
    require_real_db!();
    // Every prefix composes to a non-shrinking selection (no flicker).
    let mut e = dict_engine();
    let mut prev_len = 0;
    for prefix in ["a", "am", "ami"] {
        let mut out = String::new();
        for ch in prefix.chars() {
            out = e.translate(ch);
        }
        assert!(!out.is_empty());
        assert!(out.chars().count() >= prev_len, "prefix {prefix}");
        prev_len = out.chars().count();
        e.reset();
    }
}

#[test]
fn cached_db_words_are_canonical_bengali() {
    require_real_db!();
    // After the canonical closure at bucket-cache load, no word the search
    // path sees may contain a decomposable pair (classic leaves ~84 such rows
    // dead). NOT NFC — §bangla-nfc.
    let db = real_db();
    let mut violations = Vec::new();
    for table in avro_keyboard_parser::database::PHONEME_TABLES {
        for word in db.words_cached(table).iter() {
            for (decomposed, _) in avro_keyboard_parser::bangla::DECOMPOSED_SEQUENCES {
                if word.contains(decomposed) {
                    violations.push((*table, word.clone()));
                }
            }
        }
    }
    assert!(
        violations.is_empty(),
        "words with decomposed pairs after closure: {violations:?}"
    );
}

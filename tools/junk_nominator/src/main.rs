//! Junk-row nominator (issue #81, feeds the #78 census / option-A cleanup).
//!
//! Reads `data/Database.db3` READ-ONLY and crosses three signals per row of
//! the #78 shape class (consonant + standalone vowel + consonant):
//!   1. corpus count via the LM FST (`FstLm::unigram` — the count itself,
//!      not a boolean);
//!   2. membership in a reference wordlist (Bengali Wiktionary mainspace
//!      titles, CC-BY-SA — see data/README.md § junk-nomination);
//!   3. boundary-aware split validation: does some standalone vowel open a
//!      compound's second half with BOTH halves being dictionary rows?
//! Signals nominate; only a human convicts. The tool NEVER writes the DB;
//! the shortlist is scratch output (gitignored), same discipline as the LM
//! blobs. Deletions/edits happen in a follow-up data PR with per-row
//! provenance in data/README.md (the 2026-11-04 committed-payload
//! directive).
//!
//! Usage:
//! ```text
//! junk_nominator [--db <Database.db3>] [--lm <dir>] [--ref <file>]... [--out <file>]
//! ```
//! Defaults: db=data/Database.db3, lm=data/lm, out=data/ref/
//! junk-nomination.tsv, refs = data/ref/bnwiktionary-titles-in-ns0.txt +
//! data/ref/bangla-academy-headwords.txt +
//! data/ref/known-ref-gaps.txt (any `--ref` REPLACES the
//! defaults). A missing LM or reference file loud-skips that source
//! (require_real_lm! discipline) instead of failing.
//!
//! Reference sources (#81 ruling, 2026-11-10): bn.wiktionary ns0 titles
//! carry modern compounds but MISS medieval variant spellings — exactly the
//! rows that look junk and aren't (ভঅল, ভএল, বঅন, সঅল, …). The Bangla
//! Academy lexicon's alphabet index pages carry them; fetch with
//! `tools/junk_nominator/fetch_academy.py`. The Academy `?q=` search
//! endpoint is NOT a substitute: it matches primary headwords only, so
//! variant entries listed under another headword (জওহেরত under জহরত,
//! ভঅল under ভওয়া) are missed there.

use std::collections::HashSet;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use avro_keyboard_parser::bangla::{canonicalize_bengali, B_RR, B_RRH, B_Y};
use avro_keyboard_parser::lm::{FstLm, LanguageModel};
use rusqlite::{Connection, OpenFlags};

/// Standalone (independent) vowel letters — the class the `a`/`o`/`e` rval
/// classes expand to alongside the kars.
const VOWELS: &[char] = &['অ', 'আ', 'ই', 'ঈ', 'উ', 'ঊ', 'ঋ', 'এ', 'ঐ', 'ও', 'ঔ'];

/// Consonant letters — the nukta letters come from bangla.rs constants:
/// typing their literals risks the decomposed য+় form, which never matches
/// the canonicalized DB rows (the AGENTS.md constants rule, hit live here).
const CONSONANTS: &[char] = &[
    'ক', 'খ', 'গ', 'ঘ', 'ঙ', 'চ', 'ছ', 'জ', 'ঝ', 'ঞ', 'ট', 'ঠ', 'ড', 'ঢ', 'ণ', 'ত', 'থ', 'দ', 'ধ',
    'ন', 'প', 'ফ', 'ব', 'ভ', 'ম', 'য', 'র', 'ল', 'শ', 'ষ', 'স', 'হ', B_RR, B_RRH, B_Y,
];

fn is_vowel(c: char) -> bool {
    VOWELS.contains(&c)
}

fn is_consonant(c: char) -> bool {
    CONSONANTS.contains(&c)
}

/// Positions (char indices) of standalone vowels that sit directly between
/// two consonants — the #78 census shape. A vowel here can only be legal as
/// the opening of a compound's second half.
fn shape_hits(w: &str) -> Vec<usize> {
    let chars: Vec<char> = w.chars().collect();
    let mut hits = Vec::new();
    for i in 1..chars.len().saturating_sub(1) {
        if is_vowel(chars[i]) && is_consonant(chars[i - 1]) && is_consonant(chars[i + 1]) {
            hits.push(i);
        }
    }
    hits
}

/// Boundary-aware split validation: does any standalone vowel split the row
/// into two dictionary rows, the prefix at least two chars (a bare leading
/// consonant is not a word half)? অতএব = অত+এব validates; ভএল (ভ is one
/// char) does not.
fn split_valid(w: &str, lookup: &dyn Fn(&str) -> bool) -> bool {
    let chars: Vec<char> = w.chars().collect();
    for i in 1..chars.len() {
        if !is_vowel(chars[i]) {
            continue;
        }
        let prefix: String = chars[..i].iter().collect();
        let suffix: String = chars[i..].iter().collect();
        if prefix.chars().count() >= 2 && lookup(&prefix) && lookup(&suffix) {
            return true;
        }
    }
    false
}

/// Rough romanization hint for the reviewer — not the engine's phonetics.
fn translit(w: &str) -> String {
    let mut out = String::new();
    for c in w.chars() {
        let piece: &str = match c {
            'ক' => "k",
            'খ' => "kh",
            'গ' => "g",
            'ঘ' => "gh",
            'ঙ' => "ng",
            'চ' => "ch",
            'ছ' => "chh",
            'জ' => "j",
            'ঝ' => "jh",
            'ঞ' => "n",
            'ট' => "t",
            'ঠ' => "th",
            'ড' => "d",
            'ঢ' => "dh",
            'ণ' => "n",
            'ত' => "t",
            'থ' => "th",
            'দ' => "d",
            'ধ' => "dh",
            'ন' => "n",
            'প' => "p",
            'ফ' => "ph",
            'ব' => "b",
            'ভ' => "bh",
            'ম' => "m",
            'য' => "j",
            'র' => "r",
            'ল' => "l",
            'শ' => "sh",
            'ষ' => "s",
            'স' => "s",
            'হ' => "h",
            B_RR => "r",
            B_RRH => "rh",
            B_Y => "y",
            'অ' | 'আ' | 'া' => "a",
            'ই' | 'ঈ' | 'ি' | 'ী' => "i",
            'উ' | 'ঊ' | 'ু' | 'ূ' => "u",
            'ঋ' | 'ৃ' => "ri",
            'এ' | 'ে' => "e",
            'ঐ' | 'ৈ' => "oi",
            'ও' | 'ো' => "o",
            'ঔ' | 'ৌ' => "ou",
            '্' => "",
            'ং' => "ng",
            'ঁ' => "n",
            'ঃ' => "h",
            _ => "",
        };
        if piece.is_empty() && c != '্' {
            // Keep unknown marks visible so the reviewer sees them.
            out.push(c);
        }
        out.push_str(piece);
    }
    out
}

fn read_reference(path: &Path) -> std::io::Result<HashSet<String>> {
    let text = std::fs::read_to_string(path)?;
    // Canonicalize every line (precompose ড়/ঢ়/য়, join ে+া→ো): a list
    // authored with a decomposed nukta silently misses precomposed rows —
    // the #81 ruling's method note ("same trap can silently shrink a
    // sibling set and make a real row look unsupported"). Pinned by the
    // reference_lines_canonicalize_before_lookup test below.
    Ok(text
        .lines()
        .map(|l| canonicalize_bengali(l.trim()))
        .filter(|l| !l.is_empty() && l != "page_title")
        .collect())
}

/// The hand-review shortlist is the ভএল-shaped core: short rows whose first
/// standalone vowel sits within the first two chars. Longer nominees (names,
/// dialect verbs like the কওয়া-family) go to a clearly-labeled tail —
/// reviewable, but a different review than the junk core.
fn nominate(w: &str, n_core: &mut usize, n_tail: &mut usize) -> String {
    let chars: Vec<char> = w.chars().collect();
    let first_vowel = chars
        .iter()
        .skip(1)
        .position(|c| is_vowel(*c))
        .map(|i| i + 1);
    if chars.len() <= 5 && first_vowel.map(|p| p <= 2).unwrap_or(false) {
        *n_core += 1;
        "NOMINATE core".to_string()
    } else {
        *n_tail += 1;
        "NOMINATE tail".to_string()
    }
}

fn main() -> ExitCode {
    let mut db = PathBuf::from("data/Database.db3");
    let mut lm = PathBuf::from("data/lm");
    let mut out = PathBuf::from("data/ref/junk-nomination.tsv");
    let mut ref_args: Vec<PathBuf> = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--db" => db = args.next().unwrap_or_else(|| a.into()).into(),
            "--lm" => lm = args.next().unwrap_or_else(|| a.into()).into(),
            "--ref" => ref_args.push(args.next().unwrap_or_else(|| a.into()).into()),
            "--out" => out = args.next().unwrap_or_else(|| a.into()).into(),
            other => {
                eprintln!("unknown arg {other:?}; see the module docs for usage");
                return ExitCode::FAILURE;
            }
        }
    }

    // READ-ONLY by construction: SQLITE_OPEN_READ_ONLY makes a write from
    // this handle impossible, honoring the committed-payload directive.
    let conn = match Connection::open_with_flags(&db, OpenFlags::SQLITE_OPEN_READ_ONLY) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("cannot open {db:?} read-only: {e}");
            return ExitCode::FAILURE;
        }
    };
    let mut tables: Vec<String> = Vec::new();
    let q = |sql: &str| -> Vec<String> {
        let mut stmt = conn.prepare(sql).expect("prepare");
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .expect("query");
        rows.filter_map(|r| r.ok()).collect()
    };
    for t in q("SELECT name FROM sqlite_master WHERE type='table'") {
        if t != "Suffix" {
            tables.push(t);
        }
    }
    tables.sort();

    // The lookup set drives split validation; rows are canonicalized exactly
    // like the bucket cache (never NFC).
    let mut all: HashSet<String> = HashSet::new();
    let mut shape_rows: Vec<(String, String)> = Vec::new();
    for t in &tables {
        for row in q(&format!("SELECT Words FROM \"{t}\"")) {
            let w = canonicalize_bengali(&row);
            if !shape_hits(&w).is_empty() {
                shape_rows.push((t.clone(), w.clone()));
            }
            all.insert(w);
        }
    }

    let lm_model = FstLm::open(&lm);
    if lm_model.is_none() {
        eprintln!(
            "NOTE: no LM pack at {} — corpus column will read N/A",
            lm.display()
        );
    }
    let ref_files: Vec<PathBuf> = if ref_args.is_empty() {
        vec![
            PathBuf::from("data/ref/bnwiktionary-titles-in-ns0.txt"),
            PathBuf::from("data/ref/bangla-academy-headwords.txt"),
            // #124: forms attested via the ?q= search endpoint but never
            // surfaced by the alphabet-index crawl (medieval variants +
            // dialect verb families). Provenance header in the file.
            PathBuf::from("data/ref/known-ref-gaps.txt"),
        ]
    } else {
        ref_args
    };
    let mut reference: Vec<HashSet<String>> = Vec::new();
    for rf in &ref_files {
        match read_reference(rf) {
            Ok(set) if set.is_empty() => eprintln!("NOTE: reference list {rf:?} empty — skipped"),
            Ok(set) => {
                println!("reference: {} ({} titles)", rf.display(), set.len());
                reference.push(set);
            }
            Err(e) => eprintln!("NOTE: no reference list at {rf:?} ({e}) — skipped"),
        }
    }
    let lookup = |w: &str| all.contains(w);

    let lm = lm_model.as_ref();
    let mut rows: Vec<(String, &str, String, String, String, String, String)> = Vec::new();
    let (mut n_corpus, mut n_split, mut n_ref) = (0usize, 0, 0);
    let (mut n_core, mut n_tail) = (0usize, 0);
    for (table, w) in &shape_rows {
        let corpus = match lm.map(|l| l.unigram(w)) {
            Some(c) => c.to_string(),
            None => "N/A".into(),
        };
        let corpus_zero = lm.map(|l| l.unigram(w)) == Some(0);
        let split_ok = split_valid(w, &lookup);
        let in_ref = if reference.is_empty() {
            "N/A".to_string()
        } else if reference.iter().any(|s| s.contains(w)) {
            "YES".to_string()
        } else {
            "no".to_string()
        };
        let verdict = if lm.is_some() && corpus_zero {
            if split_ok {
                n_split += 1;
                "KEEP compound-split".to_string()
            } else if in_ref == "YES" {
                n_ref += 1;
                "KEEP ref".to_string()
            } else {
                nominate(w, &mut n_core, &mut n_tail)
            }
        } else if lm.is_none() && !split_ok && in_ref != "YES" {
            nominate(w, &mut n_core, &mut n_tail)
        } else if lm.is_some() {
            n_corpus += 1;
            "KEEP corpus".to_string()
        } else {
            n_split += 1;
            "KEEP compound-split".to_string()
        };
        rows.push((
            w.clone(),
            table,
            translit(w),
            corpus,
            in_ref,
            if split_ok { "YES" } else { "no" }.to_string(),
            verdict,
        ));
    }

    let rank = |v: &str| match v {
        "NOMINATE core" => 0,
        "NOMINATE tail" => 1,
        "KEEP ref" => 2,
        "KEEP compound-split" => 3,
        _ => 4,
    };
    rows.sort_by(|a, b| rank(&a.6).cmp(&rank(&b.6)).then_with(|| a.0.cmp(&b.0)));

    if let Some(parent) = out.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let f = std::fs::File::create(&out).expect("create output");
    let mut w = BufWriter::new(f);
    writeln!(w, "word\ttable\ttranslit\tcorpus\tref\tsplit\tverdict").unwrap();
    for (word, table, tr, corpus, rf, split, verdict) in &rows {
        writeln!(
            w,
            "{word}\t{table}\t{tr}\t{corpus}\t{rf}\t{split}\t{verdict}"
        )
        .unwrap();
    }
    w.flush().unwrap();

    println!(
        "shape-class rows: {} | KEEP corpus {} | KEEP compound-split {} | KEEP ref {} | NOMINATE core {} | NOMINATE tail {}",
        rows.len(),
        n_corpus,
        n_split,
        n_ref,
        n_core,
        n_tail
    );
    println!("shortlist: {} (scratch — not committed)", out.display());
    if n_core > 0 {
        println!("core nominees (hand-review these first):");
        for r in rows.iter().filter(|r| r.6 == "NOMINATE core").take(15) {
            println!("  {} [{}] {}", r.0, r.1, r.2);
        }
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;
    use avro_keyboard_parser::bangla::{B_A, B_AA, B_AAKAR, B_B, B_BH, B_E, B_L, B_M, B_OKAR, B_T};

    #[test]
    fn shape_class_matches_the_census_definition() {
        // ভএল = ভ+এ+ল: standalone এ between two consonants → one hit.
        let bhel = format!("{}{}{}", B_BH, B_E, B_L);
        assert_eq!(shape_hits(&bhel), vec![1]);
        // ভালো = ভ+া+ল+ো: no standalone vowel (া/ো are kars) → no hits.
        let bhalo = format!("{}{}{}{}", B_BH, B_AAKAR, B_L, B_OKAR);
        assert!(shape_hits(&bhalo).is_empty());
        // অতএব = অ+ত+এ+ব: এ sits between ত and ব → one hit at index 2.
        let ateb = format!("{}{}{}{}", B_A, B_T, B_E, B_B);
        assert_eq!(shape_hits(&ateb), vec![2]);
    }

    #[test]
    fn split_validation_requires_two_char_prefix_and_real_halves() {
        let dict: HashSet<String> = [
            format!("{}{}", B_A, B_T),                       // অত
            format!("{}{}", B_E, B_B),                       // এব
            format!("{}{}", B_AA, B_M),                      // আম
            format!("{}{}{}", B_BH, B_AA, B_L),              // ভাল
            format!("{}{}{}{}", B_BH, B_AAKAR, B_L, B_OKAR), // ভালো
        ]
        .into_iter()
        .collect();
        let lookup = |w: &str| dict.contains(w);
        // অতএব splits into the real halves অত+এব.
        let ateb = format!("{}{}{}{}", B_A, B_T, B_E, B_B);
        assert!(split_valid(&ateb, &lookup));
        // ভএল's only split has a one-char prefix (ভ) — never a word half.
        let bhel = format!("{}{}{}", B_BH, B_E, B_L);
        assert!(!split_valid(&bhel, &lookup));
        // আমআম = আম+আম.
        let amam = format!("{}{}{}{}", B_AA, B_M, B_AA, B_M);
        assert!(split_valid(&amam, &lookup));
    }

    #[test]
    fn reference_lines_canonicalize_before_lookup() {
        // #81 ruling, method note: a probe carrying decomposed য় silently
        // shrinks the sibling set and makes a real row look unsupported
        // ("worth pinning in the tool"). The loader must canonicalize — a
        // decomposed য+nukta line must match the precomposed B_Y row form.
        use avro_keyboard_parser::bangla::{B_NUKTA, B_Y, B_Z};
        let dir = std::env::temp_dir().join(format!("avro-nominator-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let path = dir.join("ref_decomposed_yah.txt");
        std::fs::write(&path, format!("page_title\n{B_Z}{B_NUKTA}\n")).expect("write");
        let set = read_reference(&path).expect("read");
        assert!(
            set.contains(&B_Y.to_string()),
            "decomposed reference line must match the precomposed row"
        );
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir(&dir);
    }
}

//! Port of the dictionary candidate search used by `ParseAndSend`:
//! `uRegExPhoneticSearch.SearchPhonetic` (bucket gating + `^pattern$` match),
//! `uSimilarSort` (Levenshtein reordering), and `Fix_ZWNJ_ZWJ`. The
//! FastSearch-ON branch is the active one (`FASTSEARCH_OFF` compiled out).

use regex::Regex;

use crate::bangla::*;
use crate::database::WordDb;
use crate::regexbuilder::{english_to_regex, english_to_regex_without_standalone_e};

/// Phoneme tables, one entry per `W_*` bucket of `uRegExPhoneticSearch.pas`:
/// `(canonical PHONEME_TABLES name, first-chars that activate it)`, names
/// matched case-insensitively by `WordDb::words` (e.g. `Nn` → `NN`). Public
/// read-only: tier0_benchmark drives the same bucket sets.
pub const BUCKETS: &[(&str, &str)] = &[
    ("A", "oa"),
    ("AA", "ia"),
    ("I", "yie"),
    ("II", "ie"),
    ("U", "uo"),
    ("UU", "uo"),
    ("RRI", "r"),
    ("E", "xea"),
    ("OI", "ao"),
    ("O", "woa"),
    ("OU", "o"),
    ("B", "b"),
    ("BH", "bv"),
    ("C", "c"),
    ("CH", "c"),
    ("D", "d"),
    ("Dd", "d"),
    ("Dh", "d"),
    ("Ddh", "d"),
    ("G", "g"),
    ("Gh", "g"),
    ("H", "zrmh"),
    ("J", "zjg"),
    ("Jh", "jz"),
    ("K", "xqkc"),
    ("Kh", "k"),
    ("L", "l"),
    ("M", "m"),
    ("N", "n"),
    ("NGA", "n"),
    ("NYA", "na"),
    ("Nn", "n"),
    ("P", "p"),
    ("Ph", "pf"),
    ("R", "r"),
    ("Rr", "r"),
    ("Rrh", "r"),
    ("S", "s"),
    ("Sh", "s"),
    ("Ss", "s"),
    ("T", "t"),
    ("Tt", "t"),
    ("Th", "t"),
    ("Tth", "t"),
    ("Y", "uoieay"),
    ("Z", "jz"),
    ("Khandatta", "t"),
];

/// Bounded compile-once regex cache for `SearchPhonetic` (uRegExPhoneticSearch
/// .pas:31 — bucket scan by first char, `^pattern$` match, sorted + deduped).
/// `Regex::new` is ~half the per-keystroke cost; FIFO eviction — the DLL
/// lives in every host process and must not leak.
#[derive(Default)]
struct PatternCache {
    map: std::collections::HashMap<String, Regex>,
    order: std::collections::VecDeque<String>,
    /// Live hit/miss counts for the per-keystroke hit-rate log (the design
    /// report's before/after numbers are warm-cache numbers).
    hits: u64,
    misses: u64,
}

impl PatternCache {
    /// Cache hit: returns a cheap clone and keeps FIFO order (no LRU
    /// refresh — plain FIFO eviction is sufficient for typing patterns).
    fn get(&self, pattern: &str) -> Option<Regex> {
        self.map.get(pattern).cloned()
    }

    /// Insert a freshly compiled regex, evicting the oldest entry at cap.
    fn insert(&mut self, pattern: &str, re: Regex) {
        if self.map.len() >= PATTERN_CACHE_CAP {
            if let Some(oldest) = self.order.pop_front() {
                self.map.remove(&oldest);
            }
        }
        self.order.push_back(pattern.to_string());
        self.map.insert(pattern.to_string(), re);
    }
}

const PATTERN_CACHE_CAP: usize = 128;

fn pattern_cache() -> &'static std::sync::Mutex<PatternCache> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<PatternCache>> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(PatternCache::default()))
}

/// Compile `pattern` once per distinct string; subsequent calls reuse the
/// cached `Regex` (cheap clone). Failed compiles are not cached (they are
/// not expected: `english_to_regex` emits valid alternations).
fn compile_cached(pattern: &str) -> Option<Regex> {
    compile_with(pattern_cache(), pattern)
}

/// Cumulative pattern-cache `(hits, misses)` since process start — the tsf
/// layer logs the live hit rate per keystroke.
pub fn pattern_cache_stats() -> (u64, u64) {
    let cache = pattern_cache().lock().unwrap_or_else(|e| e.into_inner());
    (cache.hits, cache.misses)
}

/// A poisoned lock (a panic while it was held) must not disable the
/// dictionary search for the rest of the process: recover and carry on.
fn compile_with(cache: &std::sync::Mutex<PatternCache>, pattern: &str) -> Option<Regex> {
    {
        let mut cache = cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(re) = cache.get(pattern) {
            cache.hits += 1;
            return Some(re);
        }
        cache.misses += 1;
    }
    // Compile OUTSIDE the lock: Regex::new costs 170-255us and must not
    // serialize a second searching context; the re-check keeps the FIFO
    // order vec free of duplicate entries when two contexts race.
    let re = Regex::new(pattern).ok()?;
    let mut cache = cache.lock().unwrap_or_else(|e| e.into_inner());
    if cache.get(pattern).is_none() {
        cache.insert(pattern, re.clone());
    }
    Some(re)
}

pub fn search_phonetic(search_in: &str, pattern: &str, db: &WordDb) -> Vec<String> {
    let Some(first) = search_in.chars().next() else {
        return Vec::new();
    };
    let first = first.to_ascii_lowercase();
    let full = format!("^{pattern}$");
    let Some(re) = compile_cached(&full) else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    for (table, activates) in BUCKETS {
        if !activates.contains(first) {
            continue;
        }
        for word in db.words_cached(table).iter() {
            if re.is_match(word) {
                out.push(word.clone());
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// The full `ParseAndSend` regex+search step (`RegExBuilder.Convert` +
/// `SearchPhonetic`): `None` from the builder (4-repeat bail, empty input) or
/// an unbuildable pattern yields no candidates.
pub fn regex_and_search(search_in: &str, db: &WordDb) -> Vec<String> {
    let Some(pattern) = english_to_regex(search_in) else {
        return Vec::new();
    };
    search_phonetic(search_in, &pattern, db)
}

/// The #78 candidate search: the same pipeline as [`regex_and_search`], but
/// the pattern is built without the standalone-এ route of the `a`-class
/// (recorded divergence — see
/// `regexbuilder::english_to_regex_without_standalone_e`).
///
/// A row that matches only because `a` could yield এ (ভএল for `valo`) is no
/// longer offered for that input; a row reachable through the `e`-route — the
/// same ভএল for `voel`/`bhoel` — is unaffected.
///
/// The completion lane uses the same a-route-free pattern: the `a`-part of a
/// typed prefix cannot spell এ either, so the prefix lane must not re-admit
/// the rows the exact lane just dropped.
pub fn regex_and_search_without_standalone_e(search_in: &str, db: &WordDb) -> Vec<String> {
    let Some(pattern) = english_to_regex_without_standalone_e(search_in) else {
        return Vec::new();
    };
    search_phonetic(search_in, &pattern, db)
}

/// Port of `Fix_ZWNJ_ZWJ` (clsE2BCharBased.pas:424): rewrite র + ZWNJ + ্ + য
/// to র + ZWJ + ্ + য everywhere (`DetermineZWNJ_ZWJ := ZWJ` on Win Vista+).
pub fn fix_zwnj_zwj(list: &mut [String]) {
    let needle = format!("{B_R}{ZWNJ}{B_HASANTA}{B_Z}");
    let replacement = format!("{B_R}{ZWJ}{B_HASANTA}{B_Z}");
    for w in list {
        if w.contains(&needle) {
            *w = w.replace(&needle, &replacement);
        }
    }
}

/// `Levenshtein.LD` (Levenshtein.pas:29): classic three-op distance over the
/// Delphi `string` (= UTF-16), so surrogate pairs count as two units.
pub fn levenshtein_utf16(a: &str, b: &str) -> usize {
    let a: Vec<u16> = a.encode_utf16().collect();
    let b: Vec<u16> = b.encode_utf16().collect();
    let (n, m) = (a.len(), b.len());
    if n == 0 {
        return m;
    }
    if m == 0 {
        return n;
    }
    let mut prev: Vec<usize> = (0..=m).collect();
    let mut cur = vec![0usize; m + 1];
    for (i, ca) in a.iter().enumerate() {
        cur[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cost = if ca == cb { 0 } else { 1 };
            cur[j + 1] = (cur[j] + 1).min(prev[j + 1] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[m]
}

/// Port of `SimilarSort` (uSimilarSort.pas:41): reorder `list` by ascending
/// `LD` to `source`. Classic's CustomSort is an unstable VCL quicksort, so
/// LD-tie ORDER may differ from a live classic run without being a bug
/// (§known-divergence); ours is a stable sort, ties keep the search order.
pub fn similar_sort(source: &str, list: &mut [String]) {
    list.sort_by_key(|w| levenshtein_utf16(source, w));
}

/// Phoneme-equivalence classes for the FUZZY distance only — the exact
/// matcher knows `s`≡শ/ষ/স and `n`≡ন/ণ/ং/ঁ via regex alternations, and
/// class-blind LD was the measured fuzzy-reach killer. Same class =
/// substitution cost 0; the classic [`levenshtein_utf16`] is untouched.
fn phoneme_class(c: char) -> u32 {
    match c {
        // n-family: ন ণ ঞ ং ঁ (the 'n' key's alternation + anusvara/chandrabindu)
        'ন' | 'ণ' | 'ঞ' | '\u{0982}' | '\u{0981}' => 1,
        // s-family: শ ষ স
        'শ' | 'ষ' | 'স' => 2,
        // y-family: য য়
        'য' | '\u{09DF}' => 3,
        // r-family: র ড় (the romanizer's own r-collision)
        'র' | '\u{09DC}' => 4,
        // j জ়? nothing else collides today — everything else is identity.
        _ => 1000 + c as u32,
    }
}

/// Bounded Levenshtein over chars with an early exit: `None` as soon as the
/// distance provably exceeds `max_dist`. Substitution is phoneme-class-aware
/// (see [`phoneme_class`]) and adjacent transpositions cost one edit (OSA —
/// real mistyping transposes constantly).
pub fn bounded_levenshtein(a: &str, b: &str, max_dist: usize) -> Option<usize> {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let (n, m) = (a.len(), b.len());
    if n.abs_diff(m) > max_dist {
        return None;
    }
    let mut prev_prev: Vec<usize> = Vec::new();
    let mut prev: Vec<usize> = (0..=m).collect();
    let mut cur = vec![0usize; m + 1];
    for (i, ca) in a.iter().enumerate() {
        cur[0] = i + 1;
        let mut row_min = cur[0];
        let ca_class = phoneme_class(*ca);
        for (j, cb) in b.iter().enumerate() {
            let cost = usize::from(ca_class != phoneme_class(*cb));
            let mut d = (cur[j] + 1).min(prev[j + 1] + 1).min(prev[j] + cost);
            // OSA transposition: a[i]≈b[j-1] and a[i-1]≈b[j] costs ONE edit
            // (base = d(i-1, j-1) = prev_prev[j-1]; populated for i >= 1).
            if i >= 1
                && j >= 1
                && ca_class == phoneme_class(b[j - 1])
                && phoneme_class(a[i - 1]) == phoneme_class(*cb)
            {
                d = d.min(prev_prev[j - 1] + 1);
            }
            cur[j + 1] = d;
            row_min = row_min.min(d);
        }
        if row_min > max_dist {
            return None;
        }
        prev_prev = prev.clone();
        std::mem::swap(&mut prev, &mut cur);
    }
    (prev[m] <= max_dist).then_some(prev[m])
}

/// Fuzzy-on-miss: the exact regex search found NOTHING — collect
/// dictionary rows within `max_dist` of `target` (the typed word's Bangla
/// conversion T2, NEVER the Latin input). Bucket activation follows the
/// LATIN input's first char like the exact scan, so a mistyped FIRST letter
/// is out of scope. Sorted nearest-first, capped (rank ~0.9 µs/row).
pub const MAX_FUZZY_ROWS: usize = 50;

pub fn fuzzy_and_search(
    target: &str,
    search_in: &str,
    db: &WordDb,
    max_dist: usize,
) -> Vec<(usize, String)> {
    let Some(first) = search_in.chars().next() else {
        return Vec::new();
    };
    let first = first.to_ascii_lowercase();
    let mut out: Vec<(usize, String)> = Vec::new();
    for (table, activates) in BUCKETS {
        if !activates.contains(first) {
            continue;
        }
        for word in db.words_cached(table).iter() {
            if let Some(dist) = bounded_levenshtein(target, word, max_dist) {
                out.push((dist, word.clone()));
            }
        }
    }
    out.sort();
    out.truncate(MAX_FUZZY_ROWS);
    out
}

/// Fuzzy variants: Norvig enumerate-and-filter over the LATIN side (the
/// typo is a Latin error; Bangla-side distance was the earlier failure)
/// with noisy-channel ranking (LM unigram prior). Each variant goes through
/// the real regex builder, so digraphs and phoneme classes are handled by
/// the exact matcher itself. Pure function — callable off the keystroke path.
pub const DEFAULT_ALPHABET: &[char] = &[
    'a', 'b', 'c', 'd', 'e', 'f', 'g', 'h', 'i', 'j', 'k', 'l', 'm', 'n', 'o', 'p', 'q', 'r', 's',
    't', 'u', 'v', 'w', 'x', 'y', 'z',
];

pub fn variants_and_search(
    input: &str,
    db: &WordDb,
    lm: Option<&dyn crate::lm::LanguageModel>,
    alphabet: &[char],
    max_variants: usize,
) -> Vec<String> {
    let chars: Vec<char> = input.chars().collect();
    let n = chars.len();
    if n == 0 {
        return Vec::new();
    }
    // Norvig edit-1: deletes, transposes, substitutes, inserts — deduped
    // (repeated letters produce identical variants), input itself excluded.
    let mut variants: Vec<String> = Vec::with_capacity(max_variants.min(1024));
    let push = |v: String, variants: &mut Vec<String>| {
        if v != input && variants.len() < max_variants && !variants.contains(&v) {
            variants.push(v);
        }
    };
    for i in 0..n {
        push(
            chars
                .iter()
                .enumerate()
                .filter(|(j, _)| *j != i)
                .map(|(_, c)| *c)
                .collect(),
            &mut variants,
        );
    }
    for i in 0..n.saturating_sub(1) {
        let mut v = chars.clone();
        v.swap(i, i + 1);
        push(v.into_iter().collect(), &mut variants);
    }
    for i in 0..n {
        for &l in alphabet {
            if chars[i] != l {
                let mut v = chars.clone();
                v[i] = l;
                push(v.into_iter().collect(), &mut variants);
            }
        }
    }
    for i in 0..=n {
        for &l in alphabet {
            let mut v = chars.clone();
            v.insert(i, l);
            push(v.into_iter().collect(), &mut variants);
        }
    }

    // Exact search per variant through the real builder; union + dedup.
    // The CLASSIC builder is deliberate: the a-route removal is a typing-lane
    // divergence — a typo'd variant (valp→valo) may still reach ভএল. Never
    // "fix" to the filtered builder.
    let mut out: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    for v in &variants {
        let Some(pattern) = english_to_regex(v) else {
            continue;
        };
        // Bucket by the VARIANT being searched, not the input: `search_phonetic`
        // reads the bucket from its first argument, and a variant that edits the
        // first char (bhalo→halo) lives in a different bucket than the input.
        // Bucketing by `input` here silently skipped those buckets (issue #104).
        out.extend(search_phonetic(v, &format!("^{pattern}$"), db));
    }
    // Noisy channel, v1: prior = LM unigram count (descending); error-model
    // term uniform. Without an LM, lexicographic (stable, test-friendly).
    let mut rows: Vec<(u32, String)> = out
        .into_iter()
        .map(|w| (lm.map_or(0, |m| m.unigram(&w)), w))
        .collect();
    rows.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    rows.truncate(MAX_FUZZY_ROWS);
    rows.into_iter().map(|(_, w)| w).collect()
}

/// Word completion: FULL dictionary words that EXTEND the typed prefix
/// (the exact scan minus its end anchor). Rank-then-cap — score by LM
/// unigram, keep only the top `limit` (no LM = lexicographic). `exclude`
/// removes rows the classic pipeline already produced; the CALLER derives
/// `limit` from the whole-list target.
pub fn completion_search(
    search_in: &str,
    db: &WordDb,
    lm: Option<&dyn crate::lm::LanguageModel>,
    exclude: &[String],
    limit: usize,
) -> Vec<String> {
    let Some(first) = search_in.chars().next() else {
        return Vec::new();
    };
    let Some(pattern) = english_to_regex_without_standalone_e(search_in) else {
        return Vec::new();
    };
    let first = first.to_ascii_lowercase();
    let full = format!("^{pattern}"); // NO end anchor — this is the feature
    let Some(re) = compile_cached(&full) else {
        return Vec::new();
    };
    // top-`limit` (count desc, word asc) without materializing the match set;
    // pool = 4× limit so prefix-chain slimming below can backfill from it.
    let pool_cap = limit * 4;
    let mut top: Vec<(u32, &str)> = Vec::with_capacity(pool_cap);
    // keep the Arc handles alive: `top` borrows the cached rows
    let tables: Vec<std::sync::Arc<Vec<String>>> = BUCKETS
        .iter()
        .filter(|(_, activates)| activates.contains(first))
        .map(|(table, _)| db.words_cached(table))
        .collect();
    for words in &tables {
        for word in words.iter() {
            if re.is_match(word) {
                if exclude.iter().any(|e| e == word) {
                    continue;
                }
                let count = lm.map_or(0, |m| m.unigram(word));
                let pos = top
                    .partition_point(|(c, w)| *c > count || (*c == count && *w <= word.as_str()));
                if pos == pool_cap {
                    continue;
                }
                if top.len() == pool_cap {
                    top.pop();
                }
                top.insert(pos, (count, word.as_str()));
            }
        }
    }
    // Prefix-chain slimming: a word script-extending an already-kept word is
    // skipped — two slots must not serve one typing path (ভারত + ভারতীয়).
    // A deferral, not a deletion: completion re-fires per keystroke, so the
    // longer word resurfaces once the prefix outgrows the shorter one.
    let mut kept: Vec<&str> = Vec::with_capacity(limit);
    for (_, w) in &top {
        let w: &str = w;
        if !kept.iter().any(|k| w.starts_with(k) || k.starts_with(w)) {
            kept.push(w);
            if kept.len() == limit {
                break;
            }
        }
    }
    kept.into_iter().map(|w| w.to_string()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bangla::{B_AAKAR, B_BH, B_E, B_H, B_L, B_Y};
    use crate::database::PHONEME_TABLES;

    #[test]
    fn similar_sort_stable_byte_order_is_the_pinned_divergence() {
        // Known divergence vs classic (see similar_sort, §known-divergence):
        // classic permutes LD ties via the VCL quicksort; ours is stable.
        // T1 + the full hit SET are pinned here.
        let bhal = format!("{B_BH}{B_AAKAR}{B_L}");
        let bhalo = format!("{bhal}{}", crate::bangla::B_OKAR);
        let bhoal = format!("{B_BH}{B_Y}{B_AAKAR}{B_L}");
        let bhe_l = format!("{B_BH}{B_E}{B_L}");
        let bohal = format!("{B_B}{B_H}{B_AAKAR}{B_L}");
        let bohalo = format!("{bohal}{}", crate::bangla::B_OKAR);
        let bhalo_splice = format!("{bhal}{}", crate::bangla::B_O);
        let mut v = vec![
            bohal.clone(),
            bhe_l.clone(),
            bhoal.clone(),
            bhal.clone(),
            bhalo.clone(),
            bohalo.clone(),
            bhalo_splice.clone(),
        ];
        similar_sort(&bhal, &mut v);
        assert_eq!(
            v,
            vec![bhal, bhe_l, bhoal, bhalo, bhalo_splice, bohal, bohalo]
        );
    }

    #[test]
    fn pattern_cache_bounded_and_hits() {
        let mut cache = PatternCache::default();
        let re1 = {
            if let Some(re) = cache.get("abc") {
                re
            } else {
                let re = Regex::new("abc").unwrap();
                cache.insert("abc", re.clone());
                re
            }
        };
        // Hit: same pattern, single entry.
        let re2 = cache.get("abc").expect("hit");
        assert_eq!(re2.as_str(), re1.as_str());
        assert_eq!(cache.map.len(), 1);
        // Fill to capacity: each distinct pattern is one entry, FIFO evicts
        // the oldest.
        for i in 0..PATTERN_CACHE_CAP {
            let p = format!("p{i}");
            if cache.get(&p).is_none() {
                let re = Regex::new(&p).unwrap();
                cache.insert(&p, re);
            }
        }
        assert_eq!(cache.map.len(), PATTERN_CACHE_CAP);
        assert!(!cache.map.contains_key("abc"));
        assert!(cache
            .map
            .contains_key(&format!("p{}", PATTERN_CACHE_CAP - 1)));
    }

    #[test]
    fn compile_with_survives_poisoned_lock() {
        // A panic holding the cache lock poisons it; the search must keep
        // working (miss + hit paths) for the rest of the process.
        let cache = std::sync::Mutex::new(PatternCache::default());
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = cache.lock().unwrap();
            panic!("poison the pattern cache");
        }));
        assert!(cache.is_poisoned());
        assert!(compile_with(&cache, "^abc$").is_some(), "miss path");
        assert!(compile_with(&cache, "^abc$").is_some(), "hit path");
        assert!(cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .map
            .contains_key("^abc$"));
    }

    #[test]
    fn pattern_cache_counts_hits_and_misses() {
        // Live-hit-rate instrumentation: 2 calls hit, 2 distinct patterns
        // miss. Fresh cache per test — the global one is shared.
        let cache = std::sync::Mutex::new(PatternCache::default());
        let _ = compile_with(&cache, "^abc$");
        let _ = compile_with(&cache, "^abc$");
        let _ = compile_with(&cache, "^abc$");
        let _ = compile_with(&cache, "^abd$");
        let c = cache.lock().unwrap();
        assert_eq!((c.hits, c.misses), (2, 2));
    }

    use std::sync::atomic::{AtomicU64, Ordering};

    static TEMP_DB_SEQ: AtomicU64 = AtomicU64::new(0);

    fn temp_db(rows: &[(&str, &[&str])]) -> WordDb {
        let seq = TEMP_DB_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "avro_phonetic_test_{}_{}.db3",
            std::process::id(),
            seq
        ));
        let _ = std::fs::remove_file(&path);
        let conn = rusqlite::Connection::open(&path).unwrap();
        for (table, words) in rows {
            conn.execute_batch(&format!("CREATE TABLE \"{table}\" (Words TEXT);"))
                .unwrap();
            for w in *words {
                conn.execute(
                    &format!("INSERT INTO \"{table}\" (Words) VALUES (?1)"),
                    rusqlite::params![w],
                )
                .unwrap();
            }
        }
        drop(conn);
        WordDb::open(&path).unwrap()
    }

    #[test]
    fn buckets_cover_exactly_the_phoneme_tables() {
        // Bucket names use the Delphi `W_*` casing (Nn/Tt/Th/Tth); the lookup
        // contract is case-insensitive (see `WordDb::words`).
        let names: Vec<&str> = BUCKETS.iter().map(|(t, _)| *t).collect();
        let expected: Vec<&str> = PHONEME_TABLES.to_vec();
        assert_eq!(names.len(), expected.len());
        for bucket in &names {
            assert!(expected.iter().any(|t| t.eq_ignore_ascii_case(bucket)));
        }
        for table in &expected {
            assert!(names.iter().any(|b| b.eq_ignore_ascii_case(table)));
        }
    }

    #[test]
    fn bucket_activation_sets_match_delphi_fastsearch_on() {
        // Golden: the ACTIVE (FastSearch-ON) activation conditions of
        // uRegExPhoneticSearch.pas, mechanically extracted by stripping the
        // FASTSEARCH_OFF spans; the compiled-out OFF branches are deliberately
        // not ported. Pins the NYA='an' / Y='aeiouy' classes the hand-derived
        // plan table got wrong.
        let delphi_on: &[(&str, &str)] = &[
            ("A", "ao"),
            ("AA", "ai"),
            ("B", "b"),
            ("BH", "bv"),
            ("C", "c"),
            ("CH", "c"),
            ("D", "d"),
            ("Dd", "d"),
            ("Ddh", "d"),
            ("Dh", "d"),
            ("E", "aex"),
            ("G", "g"),
            ("Gh", "g"),
            ("H", "hmrz"),
            ("I", "eiy"),
            ("II", "ei"),
            ("J", "gjz"),
            ("Jh", "jz"),
            ("K", "ckqx"),
            ("Kh", "k"),
            ("Khandatta", "t"),
            ("L", "l"),
            ("M", "m"),
            ("N", "n"),
            ("NGA", "n"),
            ("NYA", "an"),
            ("Nn", "n"),
            ("O", "aow"),
            ("OI", "ao"),
            ("OU", "o"),
            ("P", "p"),
            ("Ph", "fp"),
            ("R", "r"),
            ("RRI", "r"),
            ("Rr", "r"),
            ("Rrh", "r"),
            ("S", "s"),
            ("Sh", "s"),
            ("Ss", "s"),
            ("T", "t"),
            ("Th", "t"),
            ("Tt", "t"),
            ("Tth", "t"),
            ("U", "ou"),
            ("UU", "ou"),
            ("Y", "aeiouy"),
            ("Z", "jz"),
        ];
        assert_eq!(delphi_on.len(), BUCKETS.len(), "bucket count");
        for (name, activates) in delphi_on {
            let ours = BUCKETS
                .iter()
                .find(|(t, _)| t.eq_ignore_ascii_case(name))
                .unwrap_or_else(|| panic!("bucket {name} missing"))
                .1;
            let mut got: Vec<char> = ours.chars().collect();
            let mut want: Vec<char> = activates.chars().collect();
            got.sort();
            want.sort();
            assert_eq!(
                got, want,
                "bucket {name}: delphi {activates:?} vs ours {ours:?}"
            );
        }
    }

    #[test]
    fn every_bucket_activation_set_is_lowercase_ascii() {
        for (_, activates) in BUCKETS {
            assert!(activates.chars().all(|c| c.is_ascii_lowercase()));
        }
    }

    #[test]
    fn fix_zwnj_zwj_replaces_zwnj_with_zwj_before_hasanta() {
        let mut list = vec![
            format!("{B_R}{ZWNJ}{B_HASANTA}{B_Z}{B_AAKAR}"),
            format!("{B_R}{B_AAKAR}"),
        ];
        fix_zwnj_zwj(&mut list);
        assert_eq!(list[0], format!("{B_R}{ZWJ}{B_HASANTA}{B_Z}{B_AAKAR}"));
        assert_eq!(list[1], format!("{B_R}{B_AAKAR}"));
    }

    #[test]
    fn levenshtein_matches_delphi_semantics() {
        assert_eq!(levenshtein_utf16("", ""), 0);
        assert_eq!(levenshtein_utf16("", "abc"), 3);
        assert_eq!(levenshtein_utf16("abc", ""), 3);
        assert_eq!(levenshtein_utf16("abc", "abc"), 0);
        assert_eq!(levenshtein_utf16("kitten", "sitting"), 3);
        // Surrogate pairs count as two UTF-16 units, like Delphi's string.
        assert_eq!(levenshtein_utf16("😀", ""), 2);
        assert_eq!(levenshtein_utf16("এক", "দুই"), 3);
    }

    #[test]
    fn similar_sort_orders_by_distance_and_is_stable() {
        let mut list = vec!["তিন".to_string(), "এক".to_string(), "দুই".to_string()];
        // Distance to "এক": itself 0, "তিন" and "দুই" = 3 (3 vs 3 units).
        similar_sort("এক", &mut list);
        assert_eq!(list[0], "এক");
        assert!(list[1..].iter().all(|w| levenshtein_utf16("এক", w) == 3));

        // Stability: equal-distance entries keep their prior (byte-sorted)
        // order; classic permutes LD ties (VCL quicksort) — §known-divergence.
        let mut list = vec!["aa".to_string(), "bb".to_string(), "cc".to_string()];
        similar_sort("zz", &mut list);
        assert_eq!(list, vec!["aa", "bb", "cc"]);
    }

    #[test]
    fn search_matches_only_active_buckets_and_full_strings() {
        // 't' activates the T/Tt/Th/Tth/Khandatta buckets; 'বাবু' sits in an
        // active table but mismatches, 'খ' in a bucket 't' does not activate.
        let db = temp_db(&[("T", &["ত"]), ("A", &["বাবু"]), ("Kh", &["খ"])]);
        let results = regex_and_search("t", &db);
        assert_eq!(results, vec!["ত"]);
    }

    #[test]
    fn search_bails_on_four_repeats_and_empty_input() {
        let db = temp_db(&[("K", &["ক", "kk"])]);
        assert!(regex_and_search("kkkk", &db).is_empty());
        assert!(regex_and_search("", &db).is_empty());
    }

    #[test]
    fn digit_first_char_activates_no_bucket() {
        let db = temp_db(&[("T", &["ত"])]);
        assert!(regex_and_search("6", &db).is_empty());
    }

    #[test]
    fn decomposed_db_word_is_found_and_normalized() {
        // Precomposed is canonical but search is form-immune: a DECOMPOSED
        // row must match the precomposed-built pattern and surface canonical
        // (classic leaves such rows dead — 84 in Database.db3). §bangla-nfc.
        use crate::bangla::{B_AAKAR, B_DD, B_K, B_NUKTA, B_RR};
        let decomposed_karr = format!("{B_K}{B_AAKAR}{B_DD}{B_NUKTA}");
        let precomposed_karr = format!("{B_K}{B_AAKAR}{B_RR}");
        let db = temp_db(&[("K", &[&decomposed_karr])]);
        let hits = regex_and_search("kar", &db);
        assert_eq!(hits, vec![precomposed_karr]);
    }

    /// Regression (issue #104): the fuzzy variants search must bucket by the
    /// VARIANT's first char, not the input's. `bhalo`→`halo` (leading
    /// deletion) lives in the H bucket, which the input's first char ('b')
    /// never activates — the pre-fix code searched B/BH for the halo-shaped
    /// pattern and always missed `হাল`.
    #[test]
    fn leading_edit_variant_searches_the_variants_bucket() {
        use crate::bangla::{B_AAKAR, B_H, B_L};
        let hal = format!("{B_H}{B_AAKAR}{B_L}"); // হাল
        let db = temp_db(&[("H", &[&hal]), ("B", &[]), ("BH", &[])]);
        let rows = variants_and_search("bhalo", &db, None, DEFAULT_ALPHABET, 300);
        assert!(
            rows.iter().any(|w| *w == hal),
            "index-0 edit (bhalo→halo) must search the H bucket; got {rows:?}"
        );
    }
}

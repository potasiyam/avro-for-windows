//! Classic ParseAndSend battery — 18 golden words from the sibling Delphi
//! repo's verified 5.6.0 vs 5.7-dev report (`tests/fixtures/
//! classic_report_56_57.txt`), asserted as ANCHORS + MULTISET, never exact
//! order: classic's unstable quicksort legitimately permutes LD ties.
//! Engine config = the faithful classic base + bundled autodict.dct.
//! Known divergences are pinned by tests and never silently "fixed".
//!
//! #78: the fixture stays classic's ground truth — BYTE-UNTOUCHED, so its
//! bhalo/valo blocks still list ভএল/ভএলও (classic did offer them). The
//! rows that matched ONLY through the standalone-এ route of the `a` search
//! class are no longer offered (a recorded divergence from classic) and are
//! pinned as an explicit removal set in `a_route_removed` below.

use std::path::{Path, PathBuf};

use avro_keyboard_parser::bangla::canonicalize_bengali;
use avro_keyboard_parser::{Autocorrect, Engine, EngineOptions, WordDb};

mod common;
use common::{a_route_removed, expected_without_a_route};

fn repo_data(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../data/{name}"))
}

struct Case {
    word: String,
    t2: String,
    /// The report marks autocorrect-divergent words with
    /// "[autocorrect ON gives different parse]" on the Temp2 line.
    t2_differs: bool,
    /// The report's "5.7 list" line, split on '|'.
    expected_57: Vec<String>,
}

/// Strip the trailing "[...]" annotation and surrounding whitespace.
fn clean_value(v: &str) -> String {
    let v = v.split(" [").next().unwrap_or(v);
    v.trim().to_string()
}

fn split_items(v: &str) -> Vec<String> {
    clean_value(v)
        .split('|')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn parse_fixture(text: &str) -> Vec<Case> {
    let mut cases = Vec::new();
    let mut word = String::new();
    let mut t2 = String::new();
    let mut t2_differs = false;
    for line in text.lines() {
        if let Some(w) = line.strip_prefix("WORD: ") {
            word = w.trim().to_string();
            t2_differs = false;
        } else if line.starts_with("  char parse (Temp2)") {
            let v = line.split_once(':').expect("Temp2 line has a ':'").1;
            t2_differs = v.contains("[autocorrect");
            t2 = clean_value(v);
        } else if line.starts_with("  5.7 list") {
            // Not "5.7-cache-cleared list" — the prefix differs right after
            // "5.7", so starts_with is exact here.
            let v = line.split_once(':').expect("5.7 list line has a ':'").1;
            cases.push(Case {
                word: word.clone(),
                t2: t2.clone(),
                t2_differs,
                expected_57: split_items(v),
            });
        }
    }
    cases
}

fn canon(items: &[String]) -> Vec<String> {
    items.iter().map(|s| canonicalize_bengali(s)).collect()
}

#[test]
#[ignore = "classic battery: run with --release --ignored --nocapture; needs data/Database.db3 + data/autodict.dct"]
fn classic_pipeline_battery_5_7() {
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/classic_report_56_57.txt");
    let text = std::fs::read_to_string(&fixture)
        .unwrap_or_else(|e| panic!("read fixture {}: {e}", fixture.display()));
    let cases = parse_fixture(&text);
    assert_eq!(
        cases.len(),
        18,
        "fixture parse: expected 18 WORD blocks, got {} — parser/fixture drift",
        cases.len()
    );
    for c in &cases {
        assert_eq!(
            c.expected_57.last().map(String::as_str),
            Some(c.word.as_str()),
            "fixture sanity: {} list must end with the raw English row (eca1761)",
            c.word
        );
    }

    let opts = EngineOptions::default();
    assert!(opts.autocorrect, "classic base: autocorrect ON");
    assert!(
        !opts.smart_rank,
        "SmartRank must stay OFF for the classic battery"
    );

    let mut e = Engine::new(opts);
    e.attach_db(WordDb::open(&repo_data("Database.db3")).expect("open Database.db3"));
    e.with_autocorrect(Autocorrect::load(&repo_data("autodict.dct")));

    let mut failures: Vec<String> = Vec::new();
    for c in &cases {
        e.reset();
        for ch in c.word.chars() {
            e.translate(ch);
        }
        let actual = canon(e.last_candidates());
        let removed = a_route_removed(&c.word);
        let expected = expected_without_a_route(&c.word, &canon(&c.expected_57));

        let mut problems: Vec<String> = Vec::new();
        if actual.first() != expected.first() {
            problems.push(format!(
                "anchor list[0] (T1): expected {:?}, actual {:?}",
                expected.first(),
                actual.first()
            ));
        }
        if actual.last() != expected.last() {
            problems.push(format!(
                "anchor list[last] (raw English): expected {:?}, actual {:?}",
                expected.last(),
                actual.last()
            ));
        }
        if c.t2_differs {
            let t2 = canonicalize_bengali(&c.t2);
            if actual.get(1) != Some(&t2) {
                problems.push(format!(
                    "anchor list[1] (Temp2): expected {t2:?}, actual {:?}",
                    actual.get(1)
                ));
            }
        }
        let (mut a, mut x) = (actual.clone(), expected.clone());
        a.sort();
        x.sort();
        if a != x {
            problems.push(format!(
                "multiset mismatch:\n  expected: {expected:?}\n  actual:   {actual:?}"
            ));
        }
        // #78: the a-route-removed rows must be gone from our list.
        for r in &removed {
            if actual.contains(r) {
                problems.push(format!(
                    "a-route row {r:?} still offered (must not surface): {actual:?}"
                ));
            }
        }

        if problems.is_empty() {
            println!("PASS {:<12} ({} items)", c.word, actual.len());
        } else {
            println!("FAIL {}", c.word);
            failures.push(format!("WORD {}: {}\n", c.word, problems.join("\n  ")));
        }
    }

    assert!(
        failures.is_empty(),
        "\n{} of 18 battery words diverge from the verified classic report:\n\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// #120 edge-case extension: vowel-class edges + caps/acronym behavior,
/// ground truth generated by the source-parsing Delphi replica
/// (avro-bhalo-analysis/engine56_57.py, byte-verified against the original
/// report on all 18 baseline words). Provenance header is inside the
/// fixture. Unlike the 18-word battery, these expectations have NO
/// a-route filtering: any divergence from the replica is a bug to
/// investigate, not a fixture adjustment.
#[test]
#[ignore = "edge-case battery: run with --release --ignored --nocapture; needs data/Database.db3 + data/autodict.dct"]
fn classic_pipeline_battery_edge_cases() {
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/classic_report_edge_cases.txt");
    let text = std::fs::read_to_string(&fixture)
        .unwrap_or_else(|e| panic!("read fixture {}: {e}", fixture.display()));
    let cases = parse_fixture(&text);
    assert_eq!(
        cases.len(),
        8,
        "fixture parse: expected 8 WORD blocks, got {} — parser/fixture drift",
        cases.len()
    );

    let opts = EngineOptions::default();
    let mut e = Engine::new(opts);
    e.attach_db(WordDb::open(&repo_data("Database.db3")).expect("open Database.db3"));
    e.with_autocorrect(Autocorrect::load(&repo_data("autodict.dct")));

    let mut failures: Vec<String> = Vec::new();
    for c in &cases {
        e.reset();
        for ch in c.word.chars() {
            e.translate(ch);
        }
        let actual = canon(e.last_candidates());
        let expected = canon(&c.expected_57);

        // INTENTIONAL DIVERGENCE (8f4428d, user directive 2026-10-31):
        // capital 'H' produces bisharga (classic lowercased it to h), so
        // ALL-CAPS words parse differently. Delta vs the replica, pinned the
        // same way as the #78 a-route removals: + বঃালো (bisharga parse)
        // + বিএইচএলও (letter-name acronym), - ভএল - ভএলও (the ভ route the
        // bisharga parse displaces). If 8f4428d is ever reversed, delete
        // this overlay and the replica list must pass verbatim.
        let expected = if c.word == "BHALO" {
            let mut e = expected;
            for add in ["বঃালো", "বিএইচএএলও"] {
                if !e.contains(&add.to_string()) {
                    e.push(add.to_string());
                }
            }
            e.retain(|w| w != "ভএল" && w != "ভএলও");
            e
        } else {
            expected
        };

        let mut problems: Vec<String> = Vec::new();
        // BHALO: the intentional bisharga divergence makes বঃালো the T1
        // anchor (8f4428d); every other word anchors on the replica's T1.
        let expected_anchor = if c.word == "BHALO" {
            Some("বঃালো".to_string())
        } else {
            expected.first().cloned()
        };
        if actual.first() != expected_anchor.as_ref() {
            problems.push(format!(
                "anchor list[0] (T1): expected {:?}, actual {:?}",
                expected_anchor,
                actual.first()
            ));
        }
        let (mut a, mut x) = (actual.clone(), expected.clone());
        a.sort();
        x.sort();
        if a != x {
            problems.push(format!(
                "multiset mismatch:\n  expected (replica 5.7): {expected:?}\n  actual:   {actual:?}"
            ));
        }

        if problems.is_empty() {
            println!("PASS {:<12} ({} items)", c.word, actual.len());
        } else {
            println!("FAIL {}", c.word);
            failures.push(format!("WORD {}: {}\n", c.word, problems.join("\n  ")));
        }
    }
    assert!(
        failures.is_empty(),
        "\n{} of 8 edge-case words diverge from the replica ground truth (investigate as engine bugs, do NOT edit the fixture):\n\n{}",
        failures.len(),
        failures.join("\n")
    );
}

//! Exhaustive property tests ported from the Kani/CBMC campaign (Dec 2026).
//!
//! The Kani review proved these two invariants formally. Both domains are
//! finite and small enough that plain `cargo test` checks them exhaustively in
//! milliseconds, so the assurance is preserved without the Linux-only Kani
//! toolchain. The decision record is archived in the avro-docs repository
//! (`research/archive-Kani-Verification-Closure-2026-12-05.md`).

use avro_keyboard_parser::bangla::{is_kar, is_vowel, B_A, B_AAKAR, DECOMPOSED_SEQUENCES};

/// `is_vowel`/`is_kar` stay inside the Bengali block, and kar ⊆ vowel —
/// exhaustively over every Unicode scalar value (mirrors Kani proof
/// `vowel_and_kar_invariants`).
#[test]
fn vowel_and_kar_invariants_exhaustive() {
    // Concrete anchors: keep the test honest if the predicates were stubbed.
    assert!(is_vowel(B_A));
    assert!(is_kar(B_AAKAR));
    assert!(!is_vowel('a'));

    for cp in 0u32..=char::MAX as u32 {
        let Some(c) = char::from_u32(cp) else {
            continue;
        };
        if is_vowel(c) {
            assert!(
                (0x0985..=0x09EF).contains(&cp),
                "is_vowel(U+{cp:04X} {c:?}) outside Bengali block"
            );
        }
        if is_kar(c) {
            assert!(is_vowel(c), "is_kar(U+{cp:04X} {c:?}) but not is_vowel");
            assert!(
                (0x0985..=0x09EF).contains(&cp),
                "is_kar(U+{cp:04X} {c:?}) outside Bengali block"
            );
        }
    }
}

/// The decomposition table is exactly the five documented pairs: complete,
/// distinct keys, single-char precomposed outputs (mirrors Kani proof
/// `pair_table_is_nonempty_and_distinct`).
#[test]
fn pair_table_is_nonempty_and_distinct() {
    assert_eq!(DECOMPOSED_SEQUENCES.len(), 5);
    for (i, (d, p)) in DECOMPOSED_SEQUENCES.iter().enumerate() {
        assert!(!d.is_empty(), "pair {i} has empty decomposed key");
        assert_eq!(
            p.chars().count(),
            1,
            "pair {i} precomposed side is not a single char"
        );
        for (j, (d2, _)) in DECOMPOSED_SEQUENCES.iter().enumerate() {
            if i != j {
                assert_ne!(d, d2, "duplicate decomposed key: {d:?}");
            }
        }
    }
}

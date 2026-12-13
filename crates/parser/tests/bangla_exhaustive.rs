//! Exhaustive property tests ported from the Kani/CBMC campaign (Dec 2026).
//!
//! The Kani review proved these two invariants formally. Both domains are
//! finite and small enough that plain `cargo test` checks them exhaustively in
//! milliseconds, so the assurance is preserved without the Linux-only Kani
//! toolchain. The decision record is archived in the avro-docs repository
//! (`research/archive-Kani-Verification-Closure-2026-12-05.md`).

use avro_keyboard_parser::bangla::{
    is_kar, is_vowel, B_A, B_AA, B_AAKAR, B_E, B_EKAR, B_I, B_II, B_IIKAR, B_IKAR, B_O, B_OI,
    B_OIKAR, B_OKAR, B_OU, B_OUKAR, B_RRI, B_RRIKAR, B_U, B_UKAR, B_UU, B_UUKAR, B_VOCALIC_L,
    B_VOCALIC_LL, B_VOCALIC_LL_KAR, B_VOCALIC_L_KAR, B_VOCALIC_RR, B_VOCALIC_RR_KAR,
    DECOMPOSED_SEQUENCES,
};

/// The exact 27-character Delphi vowel list (`IsVowel`, BanglaChars.pas:194)
/// and the 12 dependent signs of `IsKar` (BanglaChars.pas:235), in codepoint
/// order. Pinned so a shrunken predicate cannot slip past the implication
/// checks in `vowel_and_kar_invariants_exhaustive`.
const EXPECTED_VOWELS: &[char] = &[
    B_A,
    B_AA,
    B_I,
    B_II,
    B_U,
    B_UU,
    B_RRI,
    B_VOCALIC_L,
    B_E,
    B_OI,
    B_O,
    B_OU,
    B_AAKAR,
    B_IKAR,
    B_IIKAR,
    B_UKAR,
    B_UUKAR,
    B_RRIKAR,
    B_VOCALIC_RR_KAR,
    B_EKAR,
    B_OIKAR,
    B_OKAR,
    B_OUKAR,
    B_VOCALIC_RR,
    B_VOCALIC_LL,
    B_VOCALIC_L_KAR,
    B_VOCALIC_LL_KAR,
];

const EXPECTED_KARS: &[char] = &[
    B_AAKAR,
    B_IKAR,
    B_IIKAR,
    B_UKAR,
    B_UUKAR,
    B_RRIKAR,
    B_VOCALIC_RR_KAR,
    B_EKAR,
    B_OIKAR,
    B_OUKAR,
    B_VOCALIC_L_KAR,
    B_VOCALIC_LL_KAR,
];

/// `is_vowel`/`is_kar` stay inside the Bengali block, and kar ⊆ vowel —
/// exhaustively over every Unicode scalar value (mirrors Kani proof
/// `vowel_and_kar_invariants`).
#[test]
fn vowel_and_kar_invariants_exhaustive() {
    // Concrete anchors: keep the test honest if the predicates were stubbed.
    assert!(is_vowel(B_A));
    assert!(is_kar(B_AAKAR));
    assert!(!is_vowel('a'));

    let mut vowels = Vec::new();
    let mut kars = Vec::new();
    for cp in 0u32..=char::MAX as u32 {
        let Some(c) = char::from_u32(cp) else {
            continue;
        };
        if is_vowel(c) {
            vowels.push(c);
            assert!(
                (0x0985..=0x09EF).contains(&cp),
                "is_vowel(U+{cp:04X} {c:?}) outside Bengali block"
            );
        }
        if is_kar(c) {
            kars.push(c);
            assert!(is_vowel(c), "is_kar(U+{cp:04X} {c:?}) but not is_vowel");
            assert!(
                (0x0985..=0x09EF).contains(&cp),
                "is_kar(U+{cp:04X} {c:?}) outside Bengali block"
            );
        }
    }

    // Exact membership, not just the implications: narrowing either predicate
    // to a subset would still satisfy kar ⊆ vowel and the anchors above.
    vowels.sort_unstable();
    kars.sort_unstable();
    let mut expected_vowels = EXPECTED_VOWELS.to_vec();
    expected_vowels.sort_unstable();
    let mut expected_kars = EXPECTED_KARS.to_vec();
    expected_kars.sort_unstable();
    assert_eq!(
        vowels, expected_vowels,
        "is_vowel membership drifted from the Delphi list"
    );
    assert_eq!(
        kars, expected_kars,
        "is_kar membership drifted from the Delphi list"
    );
}

/// The decomposition table is exactly the five documented pairs: complete,
/// distinct keys, single-char precomposed outputs (mirrors Kani proof
/// `pair_table_is_nonempty_and_distinct`).
#[test]
fn pair_table_is_nonempty_and_distinct() {
    // Content pin: length + key-distinctness alone would accept a reorder or a
    // rewrite of both sides of a pair.
    let expected: &[(&str, &str)] = &[
        ("\u{09A1}\u{09BC}", "\u{09DC}"), // ড+় → ড়
        ("\u{09A2}\u{09BC}", "\u{09DD}"), // ঢ+় → ঢ়
        ("\u{09AF}\u{09BC}", "\u{09DF}"), // য+় → য়
        ("\u{09C7}\u{09BE}", "\u{09CB}"), // ে+া → ো
        ("\u{09C7}\u{09D7}", "\u{09CC}"), // ে+ৗ → ৌ
    ];
    assert_eq!(
        DECOMPOSED_SEQUENCES, expected,
        "decomposition table content drifted"
    );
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

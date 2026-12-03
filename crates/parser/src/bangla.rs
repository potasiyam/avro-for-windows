//! Bangla character constants, ported from Avro-Keyboard's `BanglaChars.pas`
//! (MPL-2.0; see LICENSE.md). Names match the Delphi source 1:1; values are
//! the PRECOMPOSED forms (decomposed only where Unicode defines none).
//! Never NFC; build test strings from these constants, never typed literals.

// Unusual / extended vowels.
pub const B_VOCALIC_L: char = '\u{098C}'; // ঌ
pub const B_VOCALIC_LL: char = '\u{09E1}'; // ৡ
pub const B_VOCALIC_RR: char = '\u{09E0}'; // ৠ
                                           // Vowel signs (kar/matra).
pub const B_VOCALIC_RR_KAR: char = '\u{09C4}'; // ৄ
pub const B_VOCALIC_L_KAR: char = '\u{09E2}'; // ৢ
pub const B_VOCALIC_LL_KAR: char = '\u{09E3}'; // ৣ
                                               // Signs.
pub const B_NUKTA: char = '\u{09BC}'; // ়
pub const B_AVAGRAHA: char = '\u{09BD}'; // ঽ
pub const B_LENGTH_MARK: char = '\u{09D7}'; // ৗ
                                            // Bangla digits.
pub const B_0: char = '\u{09E6}';
pub const B_1: char = '\u{09E7}';
pub const B_2: char = '\u{09E8}';
pub const B_3: char = '\u{09E9}';
pub const B_4: char = '\u{09EA}';
pub const B_5: char = '\u{09EB}';
pub const B_6: char = '\u{09EC}';
pub const B_7: char = '\u{09ED}';
pub const B_8: char = '\u{09EE}';
pub const B_9: char = '\u{09EF}';
// Vowels.
pub const B_A: char = '\u{0985}'; // অ
pub const B_AA: char = '\u{0986}'; // আ
pub const B_AAKAR: char = '\u{09BE}'; // া
pub const B_I: char = '\u{0987}'; // ই
pub const B_II: char = '\u{0988}'; // ঈ
pub const B_IIKAR: char = '\u{09C0}'; // ী
pub const B_IKAR: char = '\u{09BF}'; // ি
pub const B_U: char = '\u{0989}'; // উ
pub const B_UKAR: char = '\u{09C1}'; // ু
pub const B_UU: char = '\u{098A}'; // ঊ
pub const B_UUKAR: char = '\u{09C2}'; // ূ
pub const B_RRI: char = '\u{098B}'; // ঋ
pub const B_RRIKAR: char = '\u{09C3}'; // ৃ
pub const B_E: char = '\u{098F}'; // এ
pub const B_EKAR: char = '\u{09C7}'; // ে
pub const B_O: char = '\u{0993}'; // ও
pub const B_OI: char = '\u{0990}'; // ঐ
pub const B_OIKAR: char = '\u{09C8}'; // ৈ
pub const B_OKAR: char = '\u{09CB}'; // ো
pub const B_OU: char = '\u{0994}'; // ঔ
pub const B_OUKAR: char = '\u{09CC}'; // ৌ
                                      // Consonants.
pub const B_ANUSHAR: char = '\u{0982}'; // ং
pub const B_B: char = '\u{09AC}'; // ব
pub const B_BH: char = '\u{09AD}'; // ভ
pub const B_BISHARGA: char = '\u{0983}'; // ঃ
pub const B_C: char = '\u{099A}'; // চ
pub const B_CH: char = '\u{099B}'; // ছ
pub const B_CHANDRA: char = '\u{0981}'; // ঁ
pub const B_D: char = '\u{09A6}'; // দ
pub const B_DD: char = '\u{09A1}'; // ড
pub const B_DDH: char = '\u{09A2}'; // ঢ
pub const B_DH: char = '\u{09A7}'; // ধ
pub const B_G: char = '\u{0997}'; // গ
pub const B_GH: char = '\u{0998}'; // ঘ
pub const B_H: char = '\u{09B9}'; // হ
pub const B_J: char = '\u{099C}'; // জ
pub const B_JH: char = '\u{099D}'; // ঝ
pub const B_K: char = '\u{0995}'; // ক
pub const B_KH: char = '\u{0996}'; // খ
pub const B_L: char = '\u{09B2}'; // ল
pub const B_M: char = '\u{09AE}'; // ম
pub const B_N: char = '\u{09A8}'; // ন
pub const B_NGA: char = '\u{0999}'; // ঙ
pub const B_NN: char = '\u{09A3}'; // ণ
pub const B_NYA: char = '\u{099E}'; // ঞ
pub const B_P: char = '\u{09AA}'; // প
pub const B_PH: char = '\u{09AB}'; // ফ
pub const B_R: char = '\u{09B0}'; // র
pub const B_RR: char = '\u{09DC}'; // ড় (precomposed gloss)
pub const B_RRH: char = '\u{09DD}'; // ঢ় (precomposed gloss)
pub const B_S: char = '\u{09B8}'; // স
pub const B_SH: char = '\u{09B6}'; // শ
pub const B_SS: char = '\u{09B7}'; // ষ
pub const B_T: char = '\u{09A4}'; // ত
pub const B_TH: char = '\u{09A5}'; // থ
pub const B_TT: char = '\u{099F}'; // ট
pub const B_TTH: char = '\u{09A0}'; // ঠ
pub const B_Y: char = '\u{09DF}'; // য় (precomposed gloss)
pub const B_Z: char = '\u{09AF}'; // য
                                  // Other.
pub const ASSAM_RA: char = '\u{09F0}'; // ৰ
pub const ASSAM_VA: char = '\u{09F1}'; // ৱ
pub const B_KHANDATTA: char = '\u{09CE}'; // ৎ
pub const B_DARI: char = '\u{0964}'; // ।
pub const B_HASANTA: char = '\u{09CD}'; // ্
pub const B_TAKA: char = '\u{09F3}'; // ৳
pub const ZWJ: char = '\u{200D}'; // zero-width joiner
pub const ZWNJ: char = '\u{200C}'; // zero-width non-joiner

/// `IsVowel` (BanglaChars.pas:194): first char is a vowel (including the
/// vocalic series). Mirrors the exact 27-character Delphi list.
pub fn is_vowel(c: char) -> bool {
    matches!(
        c,
        B_A | B_AA
            | B_AAKAR
            | B_I
            | B_II
            | B_IIKAR
            | B_IKAR
            | B_U
            | B_UKAR
            | B_UU
            | B_UUKAR
            | B_RRI
            | B_RRIKAR
            | B_E
            | B_EKAR
            | B_OI
            | B_OIKAR
            | B_O
            | B_OKAR
            | B_OU
            | B_OUKAR
            | B_VOCALIC_L
            | B_VOCALIC_LL
            | B_VOCALIC_RR
            | B_VOCALIC_RR_KAR
            | B_VOCALIC_L_KAR
            | B_VOCALIC_LL_KAR
    )
}

/// `IsKar` (BanglaChars.pas:235): first char is a dependent vowel sign. Note
/// this faithfully omits `B_OKAR` (ো), matching the Delphi source.
pub fn is_kar(c: char) -> bool {
    matches!(
        c,
        B_AAKAR
            | B_IIKAR
            | B_IKAR
            | B_UKAR
            | B_UUKAR
            | B_RRIKAR
            | B_EKAR
            | B_OIKAR
            | B_OUKAR
            | B_VOCALIC_RR_KAR
            | B_VOCALIC_L_KAR
            | B_VOCALIC_LL_KAR
    )
}

/// The decomposed → precomposed pairs of the Bengali canonical closure —
/// ALL two-char canonical compositions Unicode defines for Bengali. Jo-nukta
/// (জ+়) deliberately absent: Unicode defines no precomposed জ়.
pub const DECOMPOSED_SEQUENCES: &[(&str, &str)] = &[
    ("\u{09A1}\u{09BC}", "\u{09DC}"), // ড+় → ড়
    ("\u{09A2}\u{09BC}", "\u{09DD}"), // ঢ+় → ঢ়
    ("\u{09AF}\u{09BC}", "\u{09DF}"), // য+় → য়
    ("\u{09C7}\u{09BE}", "\u{09CB}"), // ে+া → ো
    ("\u{09C7}\u{09D7}", "\u{09CC}"), // ে+ৗ → ৌ
];

/// Bengali canonical closure: compose every decomposable pair, leave all
/// else byte-identical; idempotent. NOT NFC — ড়/ঢ়/য় are composition-
/// excluded, so NFC would decompose 21% of the dictionary (measured) into
/// forms the precomposed-built regexes can never match.
pub fn canonicalize_bengali(s: &str) -> String {
    let mut out = s.to_string();
    for (decomposed, precomposed) in DECOMPOSED_SEQUENCES {
        if out.contains(decomposed) {
            out = out.replace(decomposed, precomposed);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn well_known_characters_have_expected_values() {
        // Spot checks against the Delphi source (`#$9CD` == U+09CD etc.).
        assert_eq!(B_HASANTA, '\u{09CD}');
        assert_eq!(B_KHANDATTA, '\u{09CE}');
        assert_eq!(B_AAKAR, '\u{09BE}');
        assert_eq!(ZWJ, '\u{200D}');
        assert_eq!(ZWNJ, '\u{200C}');
        assert_eq!(B_DARI, '\u{0964}');
        assert_eq!(B_0, '\u{09E6}');
        assert_eq!(B_9, '\u{09EF}');
    }

    #[test]
    fn canonical_closure_composes_and_is_idempotent() {
        // All five pairs compose...
        let cases = [
            (format!("{B_DD}{B_NUKTA}"), format!("{B_RR}")),
            (format!("{B_DDH}{B_NUKTA}"), format!("{B_RRH}")),
            (format!("{B_Z}{B_NUKTA}"), format!("{B_Y}")),
            (format!("{B_EKAR}{B_AAKAR}"), format!("{B_OKAR}")),
            (format!("{B_EKAR}{B_LENGTH_MARK}"), format!("{B_OUKAR}")),
        ];
        for (decomposed, precomposed) in &cases {
            assert_eq!(&canonicalize_bengali(decomposed), precomposed);
        }
        // ...in any context, repeatedly (idempotent), and precomposed text
        // passes through byte-identical.
        let mixed = format!("ক{B_AAKAR}ভ{B_AAKAR}{B_Z}{B_NUKTA}{B_EKAR}");
        let once = canonicalize_bengali(&mixed);
        assert_eq!(once, format!("ক{B_AAKAR}ভ{B_AAKAR}{B_Y}{B_EKAR}"));
        assert_eq!(canonicalize_bengali(&once), once);
        // Jo-nukta has no precomposed form and must stay decomposed.
        let jo = format!("{B_J}{B_NUKTA}");
        assert_eq!(canonicalize_bengali(&jo), jo);
        // ASCII / untouched text is byte-identical.
        assert_eq!(canonicalize_bengali("kar"), "kar");
    }
}

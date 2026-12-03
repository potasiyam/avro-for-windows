//! English → phonetic regex builder, ported from Avro-Keyboard's
//! `clsPhoneticRegExBuilder.pas` + `Phonetic_RegExp_Constants.pas` (MPL-2.0):
//! the romanized middle of a word becomes a regex matching every Bangla
//! spelling that transcription could produce. FastSearch-ON constants; the
//! `r_*` table is mechanically generated (`rvals_generated.rs`).

use crate::bangla::*;
use crate::rvals_generated::RVALS;

/// Look up one generated `r_*` constant (empty string if unknown — mirrors a
/// Delphi `var string` that was never assigned).
fn rval(name: &str) -> &'static str {
    RVALS
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, v)| *v)
        .unwrap_or("")
}

/// Port of the 4-repeat bail in `TEnglishToRegEx.Convert`
/// (clsPhoneticRegExBuilder.pas:248): the Delphi regex is
/// `^([a-zA-Z])\1\1\1.*$` matched with `TRegex.Match(EnglishT)` — the `^`
/// anchors the capture at position 0, so the bail fires only when the input
/// STARTS with four consecutive identical ASCII letters (case-sensitive).
/// Mid-word repeats (e.g. `xaaaa`) do NOT bail in Delphi and must not here.
/// The `[a-zA-Z]` class means digits can never trigger it.
fn four_repeat_bail(input: &str) -> bool {
    let mut chars = input.chars();
    match (chars.next(), chars.next(), chars.next(), chars.next()) {
        (Some(a), Some(b), Some(c), Some(d)) => {
            a.is_ascii_alphabetic() && a == b && b == c && c == d
        }
        _ => false,
    }
}

/// Port of `TEnglishToRegEx.EscapeSpecialCharacters`
/// (clsPhoneticRegExBuilder.pas:311-358): **strips** the 14 regex
/// metacharacters plus the additional characters (incl. backtick):
/// `\ | ( ) [ ] { } ^ $ * + ? . ~ ! @ # % & - _ = ' " ; < > / , : ` `.
pub fn escape_special_characters(input: &str) -> String {
    input
        .chars()
        .filter(|&c| {
            !matches!(
                c,
                '\\' | '|'
                    | '('
                    | ')'
                    | '['
                    | ']'
                    | '{'
                    | '}'
                    | '^'
                    | '$'
                    | '*'
                    | '+'
                    | '?'
                    | '.'
                    | '~'
                    | '!'
                    | '@'
                    | '#'
                    | '%'
                    | '&'
                    | '-'
                    | '_'
                    | '='
                    | '\''
                    | '"'
                    | ';'
                    | '<'
                    | '>'
                    | '/'
                    | ','
                    | ':'
                    | '`'
            )
        })
        .collect()
}

/// `Consonent` — one of `bcdfghjklmnpqrstvwxyz` (Delphi, lowercased input).
fn is_consonent(c: char) -> bool {
    matches!(
        c,
        'b' | 'c'
            | 'd'
            | 'f'
            | 'g'
            | 'h'
            | 'j'
            | 'k'
            | 'l'
            | 'm'
            | 'n'
            | 'p'
            | 'q'
            | 'r'
            | 's'
            | 't'
            | 'v'
            | 'w'
            | 'x'
            | 'y'
            | 'z'
    )
}

/// Port of the digit alternations of `MyConvert` (clsPhoneticRegExBuilder.pas
/// lines 533-552): `(BanglaDigit|ascii|spokenBanglaWord)`. Only the `'6'`
/// case puts the ASCII digit first.
fn digit_alt(ascii: char) -> String {
    let (bangla, spoken) = match ascii {
        '0' => (B_0, format!("{B_SH}{B_UUKAR}{B_N}{B_HASANTA}{B_Z}")),
        '1' => (B_1, format!("{B_E}{B_K}")),
        '2' => (B_2, format!("{B_D}{B_UKAR}{B_I}")),
        '3' => (B_3, format!("{B_T}{B_IKAR}{B_N}")),
        '4' => (B_4, format!("{B_C}{B_AAKAR}{B_R}")),
        '5' => (B_5, format!("{B_P}{B_AAKAR}{B_CHANDRA}{B_C}")),
        '6' => (B_6, format!("{B_CH}{B_Y}")),
        '7' => (B_7, format!("{B_S}{B_AAKAR}{B_T}")),
        '8' => (B_8, format!("{B_AA}{B_TT}")),
        '9' => (B_9, format!("{B_N}{B_Y}")),
        _ => return String::new(),
    };
    if ascii == '6' {
        format!("(({ascii})|({bangla})|({spoken}))")
    } else {
        format!("(({bangla})|({ascii})|({spoken}))")
    }
}

/// Regex-builder cursor over the escaped/lowercased English input.
struct Ctx<'a> {
    chars: &'a [char],
    /// 0-based cursor (Delphi's 1-based `pos` is `p + 1`).
    p: usize,
    rs: String,
}

impl Ctx<'_> {
    /// `PrevT`: the preceding char, or none at the start.
    fn prev_t(&self) -> Option<char> {
        self.p.checked_sub(1).map(|i| self.chars[i])
    }

    /// The char `offset` positions past the cursor (Delphi's
    /// `NextCharacterAfterBlock` — `offset` == block length).
    fn after(&self, offset: usize) -> Option<char> {
        self.chars.get(self.p + offset).copied()
    }

    /// `Begining`: previous char is not `[0-9A-Za-z]`.
    fn begining(&self) -> bool {
        match self.prev_t() {
            None => true,
            Some(c) => !c.is_ascii_alphanumeric(),
        }
    }

    /// `AddRs(T)` (clsPhoneticRegExBuilder.pas:93-106): append `t` with the
    /// hasanta/fola/chandra injection depending on the neighbours; advance 1.
    fn add_rs(&mut self, t: &str) {
        let prev_c = self.prev_t().filter(|&c| is_consonent(c)).is_some();
        let next = self.after(1);
        let next_c = next.filter(|&c| is_consonent(c)).is_some();
        if prev_c && next_c {
            self.rs.push_str(&format!("{t}{}", rval("r_InjectHasanta")));
        } else if next.is_some() {
            self.rs.push_str(&format!(
                "{t}{}{}",
                rval("r_InjectFola"),
                rval("r_InjectChandraBisharga")
            ));
        } else {
            self.rs
                .push_str(&format!("{t}{}", rval("r_InjectChandraBisharga")));
        }
        self.p += 1;
    }

    /// `Cnv(Compare, IfTrue)` (lines 182-212): try to consume `compare` at the
    /// cursor; on success append `if_true` with the standard injection and
    /// advance by the block length.
    fn cnv(&mut self, compare: &str, if_true: &str) -> bool {
        let cmp: Vec<char> = compare.chars().collect();
        let i = cmp.len();
        if self.chars[self.p..].len() < i || self.chars[self.p..self.p + i] != cmp[..] {
            return false;
        }
        let last_c = is_consonent(self.chars[self.p + i - 1]);
        let next = self.after(i);
        let next_c = next.filter(|&c| is_consonent(c)).is_some();
        if last_c && next_c {
            self.rs
                .push_str(&format!("{if_true}{}", rval("r_InjectHasanta")));
        } else if next.is_some() {
            self.rs.push_str(&format!(
                "{if_true}{}{}",
                rval("r_InjectFola"),
                rval("r_InjectChandraBisharga")
            ));
        } else {
            self.rs
                .push_str(&format!("{if_true}{}", rval("r_InjectChandraBisharga")));
        }
        self.p += i;
        true
    }

    /// A single letter's chain, longest-first (idiom from the Delphi `A`..`Z`).
    fn chain(&mut self, pairs: &[(&str, &str)]) {
        for (find, r_) in pairs {
            if self.cnv(find, r_) {
                return;
            }
        }
    }
}

fn a_chain() -> [(&'static str, &'static str); 5] {
    [
        ("aa", rval("r_AA")),
        ("au", rval("r_AU")),
        ("az", rval("r_AZ")),
        ("ai", rval("r_AI")),
        ("a", rval("r_A")),
    ]
}
fn b_chain() -> [(&'static str, &'static str); 7] {
    [
        ("bdh", rval("r_BDH")),
        ("bhl", rval("r_BHL")),
        ("bh", rval("r_BH")),
        ("bb", rval("r_BB")),
        ("bd", rval("r_BD")),
        ("bv", rval("r_BV")),
        ("b", rval("r_B")),
    ]
}
fn c_chain() -> [(&'static str, &'static str); 9] {
    [
        ("chchh", rval("r_CHCHH")),
        ("cch", rval("r_CCH")),
        ("chh", rval("r_CHH")),
        ("cng", rval("r_CNG")),
        ("ch", rval("r_CH")),
        ("ck", rval("r_CK")),
        ("cc", rval("r_CC")),
        ("cn", rval("r_CN")),
        ("c", rval("r_C")),
    ]
}
fn d_chain() -> [(&'static str, &'static str); 10] {
    [
        ("dhm", rval("r_DHM")),
        ("dhn", rval("r_DHN")),
        ("dbh", rval("r_DBH")),
        ("ddh", rval("r_DDH")),
        ("dgh", rval("r_DGH")),
        ("db", rval("r_DB")),
        ("dd", rval("r_DD")),
        ("dg", rval("r_DG")),
        ("dh", rval("r_DH")),
        ("d", rval("r_D")),
    ]
}
fn e_chain() -> [(&'static str, &'static str); 3] {
    [
        ("ey", rval("r_EY")),
        ("ee", rval("r_EE")),
        ("e", rval("r_E")),
    ]
}
fn f_chain() -> [(&'static str, &'static str); 2] {
    [("ff", rval("r_FF")), ("f", rval("r_F"))]
}
fn g_chain() -> [(&'static str, &'static str); 6] {
    [
        ("ggh", rval("r_GGH")),
        ("gdh", rval("r_GDH")),
        ("ghn", rval("r_GHN")),
        ("gh", rval("r_GH")),
        ("gg", rval("r_GG")),
        ("g", rval("r_G")),
    ]
}
fn h_chain() -> [(&'static str, &'static str); 5] {
    [
        ("hl", rval("r_HL")),
        ("hh", rval("r_HH")),
        ("hm", rval("r_HM")),
        ("hn", rval("r_HN")),
        ("h", rval("r_H")),
    ]
}
fn i_chain() -> [(&'static str, &'static str); 2] {
    [("ia", rval("r_IA")), ("i", rval("r_I"))]
}
fn j_chain() -> [(&'static str, &'static str); 5] {
    [
        ("jng", rval("r_JNG")),
        ("jjh", rval("r_JJH")),
        ("jj", rval("r_JJ")),
        ("jh", rval("r_JH")),
        ("j", rval("r_J")),
    ]
}
fn k_chain() -> [(&'static str, &'static str); 13] {
    [
        ("kshm", rval("r_KSHM")),
        ("kkhm", rval("r_KKHM")),
        ("kshn", rval("r_KSHN")),
        ("kkhn", rval("r_KKHN")),
        ("ksh", rval("r_KSH")),
        ("kkh", rval("r_KKH")),
        ("kxm", rval("r_KXM")),
        ("kxn", rval("r_KXN")),
        ("kh", rval("r_KH")),
        ("kk", rval("r_KK")),
        ("ks", rval("r_KS")),
        ("kx", rval("r_KX")),
        ("k", rval("r_K")),
    ]
}
fn l_chain() -> [(&'static str, &'static str); 12] {
    [
        ("lkh", rval("r_LKH")),
        ("lgh", rval("r_LGH")),
        ("lph", rval("r_LPH")),
        ("ldh", rval("r_LDH")),
        ("lbh", rval("r_LBH")),
        ("ll", rval("r_LL")),
        ("lk", rval("r_LK")),
        ("lg", rval("r_LG")),
        ("lp", rval("r_LP")),
        ("ld", rval("r_LD")),
        ("lb", rval("r_LB")),
        ("l", rval("r_L")),
    ]
}
fn m_chain() -> [(&'static str, &'static str); 8] {
    [
        ("mbh", rval("r_MBH")),
        ("mph", rval("r_MPH")),
        ("mth", rval("r_MTH")),
        ("mm", rval("r_MM")),
        ("mb", rval("r_MB")),
        ("mp", rval("r_MP")),
        ("mt", rval("r_MT")),
        ("m", rval("r_M")),
    ]
}
fn n_chain() -> [(&'static str, &'static str); 28] {
    [
        ("ngksh", rval("r_NGKSH")),
        ("ngkkh", rval("r_NGKKH")),
        ("ngch", rval("r_NGCH")),
        ("nggh", rval("r_NGGH")),
        ("ngkx", rval("r_NGKX")),
        ("ngjh", rval("r_NGJH")),
        ("ngkh", rval("r_NGKH")),
        ("nsh", rval("r_NSH")),
        ("ndh", rval("r_NDH")),
        ("nkh", rval("r_NKH")),
        ("nth", rval("r_NTH")),
        ("ngj", rval("r_NGJ")),
        ("ngm", rval("r_NGM")),
        ("ngg", rval("r_NGG")),
        ("ngx", rval("r_NGX")),
        ("ngk", rval("r_NGK")),
        ("ngh", rval("r_NGH")),
        ("nch", rval("r_NCH")),
        ("njh", rval("r_NJH")),
        ("ngc", rval("r_NGC")),
        ("nc", rval("r_NC")),
        ("nn", rval("r_NN")),
        ("ng", rval("r_NG")),
        ("nk", rval("r_NK")),
        ("nj", rval("r_NJ")),
        ("nd", rval("r_ND")),
        ("nt", rval("r_NT")),
        ("n", rval("r_N")),
    ]
}
fn o_chain(beg: bool) -> [(&'static str, &'static str); 4] {
    [
        ("oo", rval("r_OO")),
        ("oi", rval("r_OI")),
        ("ou", rval("r_OU")),
        ("o", if beg { rval("r_OFirst") } else { rval("r_O") }),
    ]
}
fn p_chain() -> [(&'static str, &'static str); 4] {
    [
        ("phl", rval("r_PHL")),
        ("ph", rval("r_PH")),
        ("pp", rval("r_PP")),
        ("p", rval("r_P")),
    ]
}
fn q_chain() -> [(&'static str, &'static str); 2] {
    [("qq", rval("r_QQ")), ("q", rval("r_Q"))]
}
fn r_chain() -> [(&'static str, &'static str); 4] {
    [
        ("rri", rval("r_RRI")),
        ("ri", rval("r_RI")),
        ("rh", rval("r_RH")),
        ("r", rval("r_R")),
    ]
}
fn s_chain() -> [(&'static str, &'static str); 7] {
    [
        ("shsh", rval("r_SHSH")),
        ("ssh", rval("r_SSH")),
        ("shm", rval("r_SHM")),
        ("shn", rval("r_SHN")),
        ("ss", rval("r_SS")),
        ("sh", rval("r_SH")),
        ("s", rval("r_S")),
    ]
}
fn t_chain() -> [(&'static str, &'static str); 5] {
    [
        ("thth", rval("r_THTH")),
        ("tth", rval("r_TTH")),
        // The Delphi `Cnv('t``', r_T_Acnt_Acnt)` case (and its duplicate
        // `tth`) is dead: EscapeSpecialCharacters strips backticks first.
        ("tt", rval("r_TT")),
        ("th", rval("r_TH")),
        ("t", rval("r_T")),
    ]
}
fn u_chain() -> [(&'static str, &'static str); 2] {
    [("uu", rval("r_UU")), ("u", rval("r_U"))]
}
fn v_chain() -> [(&'static str, &'static str); 2] {
    [("vv", rval("r_VV")), ("v", rval("r_V"))]
}
fn w_chain() -> [(&'static str, &'static str); 1] {
    [("w", rval("r_W"))]
}
fn x_chain() -> [(&'static str, &'static str); 3] {
    [
        ("xm", rval("r_XM")),
        ("xn", rval("r_XN")),
        ("x", rval("r_X")),
    ]
}
fn y_chain() -> [(&'static str, &'static str); 1] {
    [("y", rval("r_Y"))]
}
fn z_chain() -> [(&'static str, &'static str); 4] {
    [
        ("zzh", rval("r_ZZH")),
        ("zh", rval("r_ZH")),
        ("zz", rval("r_ZZ")),
        ("z", rval("r_Z")),
    ]
}

/// Port of `TEnglishToRegEx.Convert` (lines 238-258): bail on 4-repeat,
/// lowercase, strip specials, then walk the char stream. `None` = no usable
/// regex (the Delphi `''` case).
pub fn english_to_regex(input: &str) -> Option<String> {
    if input.is_empty() {
        return None;
    }
    if four_repeat_bail(input) {
        return None;
    }
    let text = escape_special_characters(&input.to_lowercase());
    if text.is_empty() {
        return None;
    }

    let chars: Vec<char> = text.chars().collect();
    let mut ctx = Ctx {
        chars: &chars,
        p: 0,
        rs: String::new(),
    };
    loop {
        let Some(&c) = chars.get(ctx.p) else {
            break;
        };
        match c {
            '0'..='9' => ctx.add_rs(&digit_alt(c)),
            'a' => ctx.chain(&a_chain()),
            'b' => ctx.chain(&b_chain()),
            'c' => ctx.chain(&c_chain()),
            'd' => ctx.chain(&d_chain()),
            'e' => ctx.chain(&e_chain()),
            'f' => ctx.chain(&f_chain()),
            'g' => ctx.chain(&g_chain()),
            'h' => ctx.chain(&h_chain()),
            'i' => ctx.chain(&i_chain()),
            'j' => ctx.chain(&j_chain()),
            'k' => ctx.chain(&k_chain()),
            'l' => ctx.chain(&l_chain()),
            'm' => ctx.chain(&m_chain()),
            'n' => ctx.chain(&n_chain()),
            'o' => {
                let beg = ctx.begining();
                ctx.chain(&o_chain(beg));
            }
            'p' => ctx.chain(&p_chain()),
            'q' => ctx.chain(&q_chain()),
            'r' => ctx.chain(&r_chain()),
            's' => ctx.chain(&s_chain()),
            't' => ctx.chain(&t_chain()),
            'u' => ctx.chain(&u_chain()),
            'v' => ctx.chain(&v_chain()),
            'w' => ctx.chain(&w_chain()),
            'x' => ctx.chain(&x_chain()),
            'y' => ctx.chain(&y_chain()),
            'z' => ctx.chain(&z_chain()),
            // The Delphi `'`' case (skip, "bypass juktakkhar") is dead here:
            // backticks were stripped by EscapeSpecialCharacters.
            _ => ctx.add_rs(&c.to_string()),
        }
    }
    Some(ctx.rs)
}

/// The `a`-class exactly as it appears in the expanded pattern — `r_A` plus
/// the five constants that inline it verbatim (`r_AA`, `r_AI`, `r_AU`,
/// `r_AZ`, `r_IA`).
///
/// #78 divergence (recorded): the class also admits a **standalone এ** for the
/// letter `a`, while the conversion layer never produces এ from `a`
/// (`parser.rs`: `a` ⇒ আ/া; `e` ⇒ এ). A row whose এ belongs to an
/// `e`-typed word — ভএল, i.e. `voel`/`bhoel` — therefore matched `a`-typed
/// inputs (`valo`/`bhalo`) it can never be spelled for. The variant below
/// drops that route: `a` never yields এ.
fn a_class_without_standalone_e() -> String {
    rval("r_A")
        .replace(&format!("[{}{}]", B_A, B_E), &format!("[{}]", B_A))
        .replace(&format!("[{}{}]", B_AA, B_E), &format!("[{}]", B_AA))
}

/// Same builder as [`english_to_regex`] with the standalone-এ route removed
/// from the `a`-class (#78 divergence). The generated `r_*` table is NOT
/// touched and classic's pattern stays reachable through
/// [`english_to_regex`] — provenance, the parity tests and the comparison
/// harness all use it.
pub fn english_to_regex_without_standalone_e(input: &str) -> Option<String> {
    let pattern = english_to_regex(input)?;
    let a_class = rval("r_A");
    // `rval` mirrors a Delphi `var string` that was never assigned (empty);
    // for `r_A` that cannot happen (the table is static and generated), and
    // silently degrading to classic behaviour would make the divergence
    // vanish without a trace — fail loudly in debug builds instead.
    debug_assert!(
        !a_class.is_empty(),
        "r_A lookup failed — the #78 a-route filter would silently degrade to classic"
    );
    if a_class.is_empty() {
        // Stay silent-by-design: this pure crate cannot log (log gate) or
        // panic (COM panic safety). The watchdog is the test
        // `r_a_table_entry_supports_the_a_route_filter`.
        return Some(pattern);
    }
    Some(pattern.replace(a_class, &a_class_without_standalone_e()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn r_a_table_entry_supports_the_a_route_filter() {
        // Without these preconditions the #78 filter degrades to a silent
        // no-op, and this pure crate can neither log nor panic — the test
        // is the only watchdog.
        let r_a = rval("r_A");
        assert!(
            !r_a.is_empty(),
            r#"rval("r_A") empty — the #78 filter would silently degrade to classic"#
        );
        assert!(
            r_a.contains(&format!("[{}{}]", B_A, B_E)),
            "r_A must contain the [অএ] class the filter replaces: {r_a}"
        );
        assert!(
            r_a.contains(&format!("[{}{}]", B_AA, B_E)),
            "r_A must contain the [আএ] class the filter replaces: {r_a}"
        );
        // Every constant the assembled pattern can reach the filter's class
        // texts through must still exist.
        for name in ["r_A", "r_AA", "r_AI", "r_AU", "r_AZ", "r_IA"] {
            assert!(
                !rval(name).is_empty(),
                "rval({name}) empty — a-route filter reachability broken"
            );
        }
    }

    #[test]
    fn golden_ami_builds_a_regex() {
        // "a" consumes via the a-chain, then the injected fola+chandra pair
        // hooks the following consonant; "m"/"i" close the word.
        let re = english_to_regex("ami").unwrap();
        assert!(re.contains('আ'), "got {re}");
        assert!(re.contains('ম'), "got {re}");
        assert!(re.contains("(্[যবম])?"), "got {re}");
        assert!(re.contains("([ঃঁ]?)"), "got {re}");
    }

    #[test]
    fn golden_ka_is_prefix_plus_va_kar() {
        let re = english_to_regex("ka").unwrap();
        assert!(re.contains(B_K), "got {re}");
        assert!(re.contains(B_AAKAR), "got {re}");
    }

    #[test]
    fn digits_emit_full_alternations_in_source_order() {
        // '6' is the one case where the ASCII digit comes first.
        let re = english_to_regex("6").unwrap();
        assert!(re.starts_with("((6)|"), "got {re}");
        let re4 = english_to_regex("4").unwrap();
        assert!(re4.starts_with("(("), "got {re4}");
        assert!(re4.contains("4"), "got {re4}");
        assert!(re4.contains("চার"), "got {re4}");
        // '0' spoken form is শূন্য (শ ূ ন ্ য), faithful to the source.
        let re0 = english_to_regex("0").unwrap();
        assert!(re0.contains("শূন্য"), "got {re0}");
    }

    #[test]
    fn four_repeat_bails_on_ascii_letters_only() {
        assert_eq!(english_to_regex("aaaa"), None);
        assert_eq!(english_to_regex("AAAA"), None);
        assert_eq!(english_to_regex("aaaab"), None);
        // Case-sensitivity like .NET's backreference: not four identical.
        assert!(english_to_regex("aAaa").is_some());
        assert!(english_to_regex("abcd").is_some());
        // The `[a-zA-Z]` anchor: digits must NOT bail.
        assert!(english_to_regex("1111").is_some());
    }

    #[test]
    fn four_repeat_bail_is_start_anchored_like_delphi() {
        // Delphi bails only when the input STARTS with four identical ASCII
        // letters (`^([a-zA-Z])\1\1\1.*$`, clsPhoneticRegExBuilder.pas:248 —
        // `theRegex.Match(EnglishT)` with `^` anchoring the capture at
        // position 0): mid-word repeats still build a regex.
        assert!(english_to_regex("xaaaa").is_some());
        assert!(english_to_regex("kaaaa").is_some());
        // Start-anchored four repeats bail.
        assert_eq!(english_to_regex("aaaak"), None);
    }

    #[test]
    fn specials_are_stripped_not_escaped() {
        assert_eq!(escape_special_characters("a.b*c"), "abc");
        assert_eq!(escape_special_characters("a b"), "a b");
        assert_eq!(escape_special_characters("ka+ta"), "kata");
        assert_eq!(escape_special_characters("''\"`"), "");
    }

    #[test]
    fn empty_or_all_stripped_input_no_regex() {
        assert_eq!(english_to_regex(""), None);
        assert_eq!(english_to_regex("..."), None);
        assert_eq!(english_to_regex("``"), None);
    }

    #[test]
    fn o_begining_vs_midword_use_different_constants() {
        // Leading o must be mandatory; mid-word o is optional (r_O ends `)?`).
        let lead = english_to_regex("o").unwrap();
        let mid = english_to_regex("to").unwrap();
        assert!(lead.contains("|("), "got {lead}"); // r_OFirst has no trailing '?'
        assert!(mid.contains("))?"), "got {mid}"); // r_O is optional
    }

    #[test]
    fn backtick_is_stripped_before_conversion() {
        // `t`` z` etc. — the backtick never reaches the converter, so it
        // behaves exactly like "t". Matches the stripped-Delphi behavior.
        assert_eq!(english_to_regex("t``"), english_to_regex("t"));
        assert_eq!(english_to_regex("ka``"), english_to_regex("ka"));
    }

    #[test]
    fn generated_table_lookup_has_key_fixtures() {
        // Spot values straight from the Delphi strings we read while auditing.
        assert_eq!(rval("r_InjectFola"), "(্[যবম])?");
        assert_eq!(rval("r_InjectHasanta"), "(্?)");
        assert_eq!(rval("r_InjectChandraBisharga"), "([ঃঁ]?)");
        assert_eq!(rval("r_T_Acnt_Acnt"), "(ৎ)");
        assert_eq!(rval("r_K"), "(ক)");
        assert_eq!(rval("r_TT"), "(([তটৎ])(্?)(([তটৎ]))?)");
        // Constants avoid typed-literal NFC ambiguity (§bangla-nfc).
        assert_eq!(
            rval("r_W"),
            format!("({B_O}|({B_O}{B_Y})|({B_HASANTA}{B_B}))")
        );
        // Unknown name mirrors the never-assigned Delphi var: empty.
        assert_eq!(rval("r_Nope"), "");
    }

    #[test]
    fn bangla_passthrough_survives_stripping_and_is_wrapped() {
        // Non-ASCII (Bangla) chars are not stripped and flow through AddRs.
        let re = english_to_regex("অ").unwrap();
        assert!(re.contains('অ'), "got {re}");
        assert!(re.contains("([ঃঁ]?)"), "got {re}");
    }

    #[test]
    fn every_output_compiles_under_the_regex_crate() {
        // Proves the generated table produces patterns the `regex` crate
        // accepts end-to-end (nothing needs backrefs; see the 4-repeat bail).
        for input in [
            "a", "ami", "ka", "bhalo", "dhaka", "kolkata", "purbo", "dhormo", "rri", "6", "4", "0",
            "a`", "t``", "chchh", "ngkksh", "por", "obong", "to", "shopta", "bissho",
        ] {
            let Some(re) = english_to_regex(input) else {
                panic!("no regex for {input:?}");
            };
            if let Err(e) = regex::Regex::new(&re) {
                panic!("{input:?} -> invalid regex {re:?}: {e}");
            }
        }
    }
}

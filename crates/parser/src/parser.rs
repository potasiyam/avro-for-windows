//! Faithful Rust port of the Avro-Keyboard phonetic engine,
//! `clsEnglishToBangla.pas` (MPL-2.0) — mirrors the Delphi structure 1:1:
//! ordered `Cnv` rules (no generic longest-match pass), `PrevT`/`NextT`/
//! `Begining` context checks, the autocorrect `dict` global, preserved quirks.

use std::collections::HashMap;

use crate::bangla::*;

/// Avro phonetic parser: English (romanized) input -> Bangla.
#[derive(Debug, Clone)]
pub struct PhoneticParser {
    /// Autocorrect dictionary (key: English word, value: Bangla) — the
    /// ported `dict` global from `uAutoCorrect.pas`.
    dict: HashMap<String, String>,
    /// `AutoCorrect` switch on `TEnglishToBangla`; defaults on (`Create`).
    autocorrect: bool,
    /// `EnableJoNukta` switch: `true` lets `J` produce য়. Avro's registry
    /// default is 'NO' (Shift+J → জ), so the parser default is `false`.
    enable_jo_nukta: bool,
}

impl Default for PhoneticParser {
    fn default() -> Self {
        Self {
            dict: HashMap::new(),
            autocorrect: true,
            enable_jo_nukta: false,
        }
    }
}

impl PhoneticParser {
    /// Parser with Avro-compatible defaults (autocorrect off unless a dict is
    /// loaded, jo-nukta off — Avro's registry default).
    pub fn new() -> Self {
        Self::default()
    }

    /// Parser over the canonical Avro behavior, no autocorrect dictionary.
    pub fn avro() -> Self {
        Self::new()
    }

    /// Set the autocorrect dictionary and enable autocorrect.
    pub fn with_autocorrect(&mut self, dict: HashMap<String, String>) -> &mut Self {
        self.dict = dict;
        self.autocorrect = true;
        self
    }

    /// Set the `AutoCorrect` switch directly (dict stays loaded either way).
    pub fn set_autocorrect_enabled(&mut self, enabled: bool) -> &mut Self {
        self.autocorrect = enabled;
        self
    }

    /// Set the jo-nukta switch.
    pub fn with_jo_nukta(&mut self, enabled: bool) -> &mut Self {
        self.enable_jo_nukta = enabled;
        self
    }

    /// Convert a romanized word to Bangla. Equivalent to
    /// `TEnglishToBangla.Convert`.
    pub fn convert(&self, english: &str) -> String {
        if english.is_empty() {
            return String::new();
        }

        // "As is" support: if the input itself is a dict entry mapping to
        // itself, pass it through unchanged.
        if self.autocorrect {
            if let Some(item) = self.dict.get(english) {
                if english == item {
                    return english.to_string();
                }
            }
        }

        let eng = self.correct_case(english);

        if self.autocorrect {
            if let Some(item) = self.dict.get(&eng) {
                return self.my_convert(item);
            }

            // Whole word not in dict: try stripping ignorable punctuation.
            let (start_ignore, mid_main, end_ignore) = self.cut_text(&eng);
            if let Some(item) = self.dict.get(&mid_main) {
                let mut out = String::new();
                if !start_ignore.is_empty() {
                    out.push_str(&self.my_convert(&start_ignore));
                }
                if !mid_main.is_empty() {
                    out.push_str(&self.my_convert(item));
                }
                if !end_ignore.is_empty() {
                    out.push_str(&self.my_convert(&end_ignore));
                }
                out
            } else {
                // Autocorrect on but word not found even after stripping.
                self.my_convert(&eng)
            }
        } else {
            self.my_convert(&eng)
        }
    }

    /// Port of `CorrectCase`: preserve case for the listed letters,
    /// lowercase everything else (with `J` conditional on jo-nukta).
    /// DIVERGENCE (§engine-quirks, user directive): `H` is preserved
    /// (classic lowercased it, making `H` ≡ `h`) so capital H can carry its
    /// own meaning (bisharga) in the main loop.
    fn correct_case(&self, input: &str) -> String {
        let mut out = String::with_capacity(input.len());
        for c in input.chars() {
            match c {
                'o' | 'O' | 'i' | 'I' | 'u' | 'U' | 'd' | 'D' | 'g' | 'G' | 'j' | 'n' | 'N'
                | 'r' | 'R' | 's' | 'S' | 't' | 'T' | 'y' | 'Y' | 'z' | 'Z' | 'H' => out.push(c),
                'J' if self.enable_jo_nukta => out.push(c),
                other => out.push(other.to_ascii_lowercase()),
            }
        }
        out
    }

    /// Port of `CutText` in `clsEnglishToBangla.pas`: split into leading
    /// ignorable punctuation, main word, and trailing ignorable punctuation.
    /// Crate-visible only so the #104 pin test can compare this dict lane with
    /// the autocorrect lane's `engine::cut_text`; no runtime behavior change.
    pub(crate) fn cut_text(&self, input: &str) -> (String, String, String) {
        let chars: Vec<char> = input.chars().collect();
        let n = chars.len();

        // Leading ignorable run.
        let mut p: usize = 0;
        for i in 0..n {
            match chars[i] {
                '~' | '!' | '@' | '#' | '%' | '&' | '*' | '(' | ')' | '-' | '_' | '=' | '+'
                | '[' | ']' | '{' | '}' | '\'' | '"' | ';' | '<' | '>' | '/' | '?' | '|' | '\\'
                | '.' => p = i + 1,
                ',' => {
                    if i + 1 < n && chars[i + 1] == ',' {
                        break;
                    } else {
                        p = i + 1;
                    }
                }
                ':' => {
                    if i + 1 < n && chars[i + 1] == '`' {
                        p = i + 1;
                    } else {
                        break;
                    }
                }
                '`' => {
                    if i >= 1 && (chars[i - 1] == '.' || chars[i - 1] == ':') {
                        p = i + 1;
                    } else {
                        break;
                    }
                }
                _ => break,
            }
        }

        // Trailing ignorable run (scan the remainder in reverse).
        let rev: Vec<char> = chars[p..].iter().rev().cloned().collect();
        let mut q: usize = 0;
        for i in 0..n.saturating_sub(p) {
            match rev[i] {
                '~' | '!' | '@' | '#' | '%' | '&' | '*' | '(' | ')' | '-' | '_' | '=' | '+'
                | '[' | ']' | '{' | '}' | '\'' | '"' | ';' | '<' | '>' | '/' | '.' | '?' | '|'
                | '\\' => q = i + 1,
                ',' => {
                    if i + 1 < rev.len() && rev[i + 1] == ',' {
                        break;
                    } else {
                        q = i + 1;
                    }
                }
                '`' => {
                    if i + 1 < rev.len() && (rev[i + 1] == ':' || rev[i + 1] == '.') {
                        q = i + 1;
                    } else {
                        break;
                    }
                }
                ':' => {
                    if i >= 1 && rev[i - 1] == '`' {
                        q = i + 1;
                    } else {
                        break;
                    }
                }
                _ => break,
            }
        }

        let start_ignore: String = chars[..p].iter().collect();
        let end_ignore: String = chars[n - q..].iter().collect();
        let mid_main: String = chars[p..n - q].iter().collect();

        (start_ignore, mid_main, end_ignore)
    }

    /// Port of `MyConvert`: the procedural transducer over `pEnglishText`.
    /// `text` must already be case-corrected.
    fn my_convert(&self, text: &str) -> String {
        Machine::new(text, self).run()
    }
}

/// Working state of one conversion pass (the `pEnglishText`/`pos`/`RS`
/// fields of the Delphi class). `pos` is a zero-based *character* index into
/// `text`, matching Delphi's one-based cursor offset by one.
struct Machine<'a> {
    text: Vec<char>,
    pos: usize,
    rs: String,
    parser: &'a PhoneticParser,
}

// The handler `return`s mirror Delphi's `if Cnv(...) then Exit;` control
// flow; keeping them explicit aids the 1:1 port even where redundant.
#[allow(
    clippy::needless_return,
    clippy::collapsible_if,
    clippy::if_same_then_else
)]
impl<'a> Machine<'a> {
    fn new(text: &'a str, parser: &'a PhoneticParser) -> Self {
        Self {
            text: text.chars().collect(),
            pos: 0,
            rs: String::new(),
            parser,
        }
    }

    /// `Cnv`: if `compare` matches at the cursor, append `if_true` and advance
    /// by its length.
    fn cnv(&mut self, compare: &str, if_true: &str) -> bool {
        let c: Vec<char> = compare.chars().collect();
        if self.text[self.pos..].starts_with(&c[..]) {
            self.rs.push_str(if_true);
            self.pos += c.len();
            true
        } else {
            false
        }
    }

    /// `AddRs`: append and consume one character.
    fn add_rs(&mut self, t: char) {
        self.rs.push(t);
        self.pos += 1;
    }

    /// `AddRsEx`: append and consume `p` characters.
    fn add_rs_ex(&mut self, t: &str, p: usize) {
        self.rs.push_str(t);
        self.pos += p;
    }

    /// `PrevT`: character before the cursor, or `'\0'` at the start.
    fn prev_t(&self) -> char {
        if self.pos >= 1 {
            self.text[self.pos - 1]
        } else {
            '\0'
        }
    }

    /// `PrevTEx(Position)`: character `Position` back, or `'\0'` if OOB.
    fn prev_t_ex(&self, position: usize) -> char {
        if self.pos >= position {
            self.text[self.pos - position]
        } else {
            '\0'
        }
    }

    /// `NextT`: character after the cursor, or `'\0'` at the end.
    fn next_t(&self) -> char {
        if self.pos + 1 < self.text.len() {
            self.text[self.pos + 1]
        } else {
            '\0'
        }
    }

    /// `NextTEx(iLength, skipstart)`: substring starting `skipstart+1` chars
    /// after the cursor, up to `iLength` chars (may be shorter at the end).
    /// Delphi 1-based `pos` → the 0-based start is `self.pos + skipstart + 1`;
    /// the trailing `+1` is essential (e.g. the char AFTER an `rr` reph pair).
    /// §delphi-index.
    fn next_t_ex(&self, len: usize, skipstart: usize) -> String {
        let start = self.pos + skipstart + 1;
        if start >= self.text.len() {
            return String::new();
        }
        self.text[start..].iter().take(len).collect()
    }

    /// `Begining`: true when the previous character is not alphanumeric
    /// (empty counts as beginning).
    fn begining(&self) -> bool {
        let t = self.prev_t();
        t == '\0' || !t.is_ascii_alphanumeric()
    }

    /// `Vowel`.
    fn is_vowel(&self, t: char) -> bool {
        matches!(t.to_ascii_lowercase(), 'a' | 'e' | 'i' | 'o' | 'u')
    }

    /// `Consonent` (Delphi's spelling).
    fn is_consonant(&self, t: char) -> bool {
        matches!(
            t.to_ascii_lowercase(),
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

    /// `Number`.
    fn is_number(&self, t: char) -> bool {
        t.is_ascii_digit()
    }

    fn run(&mut self) -> String {
        while self.pos < self.text.len() {
            let tt = self.text[self.pos];
            match tt {
                // Numbers first.
                '0' => self.add_rs(B_0),
                '1' => self.add_rs(B_1),
                '2' => self.add_rs(B_2),
                '3' => self.add_rs(B_3),
                '4' => self.add_rs(B_4),
                '5' => self.add_rs(B_5),
                '6' => self.add_rs(B_6),
                '7' => self.add_rs(B_7),
                '8' => self.add_rs(B_8),
                '9' => self.add_rs(B_9),
                // Vowels.
                'o' => self.small_o(),
                'a' | 'A' => self.a_vowel(),
                'i' => self.i_vowel(B_I, B_IKAR),
                'I' => self.i_vowel(B_II, B_IIKAR),
                'u' => self.i_vowel(B_U, B_UKAR),
                'U' => self.i_vowel(B_UU, B_UUKAR),
                'e' | 'E' => self.e_vowel(),
                'O' => self.o_vowel(),
                // Consonants.
                'k' => self.k(),
                'G' | 'g' => self.g(),
                'N' | 'n' => self.n(),
                'c' => self.c(),
                'J' | 'j' => self.j(),
                'T' | 't' => self.t(),
                'D' | 'd' => self.d(),
                'p' | 'f' => self.p(),
                'b' | 'v' => self.b(),
                'm' => self.m(),
                'z' => self.add_rs(B_Z),
                'Z' => self.z_handling(),
                'R' | 'r' => self.r(),
                'l' => self.l(),
                'S' | 's' => self.s(),
                'h' => self.h(),
                // INTENTIONAL DIVERGENCE (§engine-quirks): capital 'H'
                // produces bisharga (classic lowercased it to ≡ 'h').
                'H' => self.add_rs(B_BISHARGA),
                'y' => self.y_handling(),
                'Y' => self.add_rs(B_Y),
                'w' => self.w_handling(),
                'q' => self.add_rs(B_K),
                'x' => {
                    if self.begining() {
                        self.add_rs_ex(&format!("{B_E}{B_K}{B_HASANTA}{B_S}"), 1);
                    } else {
                        self.add_rs_ex(&format!("{B_K}{B_HASANTA}{B_S}"), 1);
                    }
                }
                // Symbols.
                '.' => self.dot(),
                // INTENTIONAL DIVERGENCE from classic (user directive
                // 2026-10-31): bare ':' types a literal ASCII colon and
                // ':`' produces bisharga — classic was the reverse
                // (':' → bisharga, ':`' → literal ':').
                ':' => {
                    if self.next_t() != '`' {
                        self.add_rs(':');
                    } else {
                        self.add_rs_ex(&B_BISHARGA.to_string(), 2);
                    }
                }
                '^' => {
                    if self.next_t() != '`' {
                        self.add_rs(B_CHANDRA);
                    } else {
                        self.add_rs_ex("^", 2);
                    }
                }
                ',' => {
                    if self.next_t() == ',' {
                        self.add_rs_ex(&format!("{B_HASANTA}{ZWNJ}"), 2);
                    } else {
                        self.add_rs(',');
                    }
                }
                '$' => self.add_rs(B_TAKA),
                // Backtick: skip (bypasses juktakkhar making).
                '`' => self.pos += 1,
                // Anything else passes through as-is.
                other => self.add_rs(other),
            }
        }
        std::mem::take(&mut self.rs)
    }

    // ---- Vowel handlers ------------------------------------------------

    fn a_vowel(&mut self) {
        if self.next_t() == 'Z' {
            self.add_rs_ex(&format!("{B_A}{B_HASANTA}{B_Z}{B_AAKAR}"), 2);
        } else if self.begining() && self.next_t() != '`' {
            self.add_rs(B_AA);
        } else if !self.is_consonant(self.prev_t()) && self.prev_t() != 'a' && self.next_t() != '`'
        {
            self.add_rs_ex(&format!("{B_Y}{B_AAKAR}"), 1);
        } else if self.next_t() == '`' {
            self.add_rs_ex(&B_AAKAR.to_string(), 2);
        } else if self.prev_t() == 'a' && self.next_t() != '`' {
            self.add_rs(B_AA);
        } else {
            self.add_rs(B_AAKAR);
        }
    }

    fn i_vowel(&mut self, standalone: char, kar: char) {
        if (!self.is_consonant(self.prev_t()) || self.begining()) && self.next_t() != '`' {
            self.add_rs(standalone);
        } else if self.next_t() == '`' {
            self.add_rs_ex(&kar.to_string(), 2);
        } else {
            self.add_rs(kar);
        }
    }

    fn e_vowel(&mut self) {
        if (!self.is_consonant(self.prev_t()) || self.begining()) && self.next_t() != '`' {
            if self.next_t() == 'e' {
                self.add_rs_ex(&B_II.to_string(), 2);
            } else {
                self.add_rs(B_E);
            }
        } else if self.next_t() == '`' {
            self.add_rs_ex(&B_EKAR.to_string(), 2);
        } else {
            if self.next_t() == 'e' {
                self.add_rs_ex(&B_IIKAR.to_string(), 2);
            } else {
                self.add_rs(B_EKAR);
            }
        }
    }

    fn o_vowel(&mut self) {
        if self.cnv("OI`", &B_OIKAR.to_string())
            || self.cnv("OU`", &B_OUKAR.to_string())
            || self.cnv("O`", &B_OKAR.to_string())
        {
            return;
        }
        if !self.is_consonant(self.prev_t()) || self.begining() {
            if self.cnv("OI", &B_OI.to_string())
                || self.cnv("OU", &B_OU.to_string())
                || self.cnv("O", &B_O.to_string())
            {
                return;
            }
        } else if self.cnv("OI", &B_OIKAR.to_string())
            || self.cnv("OU", &B_OUKAR.to_string())
            || self.cnv("O", &B_OKAR.to_string())
        {
            return;
        }
    }

    fn small_o(&mut self) {
        if (!self.is_consonant(self.prev_t()) || self.begining()) && self.next_t() != '`' {
            if self.cnv("oo", &B_U.to_string()) || self.cnv("oZ", &format!("{B_A}{B_HASANTA}{B_Z}"))
            {
                return;
            }
            if self.is_vowel(self.prev_t()) && self.prev_t() != 'o' {
                if self.cnv("o", &B_O.to_string()) {
                    return;
                }
            } else if self.cnv("o", &B_A.to_string()) {
                return;
            }
        }
        if self.cnv("oo", &B_UKAR.to_string()) || self.cnv("o`", "") || self.cnv("o", "") {
            return;
        }
    }

    // ---- Consonant handlers --------------------------------------------

    fn b(&mut self) {
        if self.cnv("bdh", &format!("{B_B}{B_HASANTA}{B_DH}"))
            || self.cnv("bhl", &format!("{B_BH}{B_HASANTA}{B_L}"))
            || self.cnv("bj", &format!("{B_B}{B_HASANTA}{B_J}"))
            || self.cnv("bd", &format!("{B_B}{B_HASANTA}{B_D}"))
            || self.cnv("bb", &format!("{B_B}{B_HASANTA}{B_B}"))
            || self.cnv("bl", &format!("{B_B}{B_HASANTA}{B_L}"))
            || self.cnv("bh", &B_BH.to_string())
            || self.cnv("vl", &format!("{B_BH}{B_HASANTA}{B_L}"))
            || self.cnv("b", &B_B.to_string())
            || self.cnv("v", &B_BH.to_string())
        {
            return;
        }
    }

    fn c(&mut self) {
        if self.cnv("cNG", &format!("{B_C}{B_HASANTA}{B_NYA}"))
            || self.cnv("cch", &format!("{B_C}{B_HASANTA}{B_CH}"))
            || self.cnv("cc", &format!("{B_C}{B_HASANTA}{B_C}"))
            // `chh` conjunct is commented out in the source.
            || self.cnv("ch", &B_CH.to_string())
            || self.cnv("c", &B_C.to_string())
        {
            return;
        }
    }

    fn d(&mut self) {
        if self.cnv("dhn", &format!("{B_DH}{B_HASANTA}{B_N}"))
            || self.cnv("dhm", &format!("{B_DH}{B_HASANTA}{B_M}"))
            || self.cnv("dgh", &format!("{B_D}{B_HASANTA}{B_GH}"))
            || self.cnv("ddh", &format!("{B_D}{B_HASANTA}{B_DH}"))
            || self.cnv("dbh", &format!("{B_D}{B_HASANTA}{B_BH}"))
            || self.cnv("dv", &format!("{B_D}{B_HASANTA}{B_BH}"))
            || self.cnv("dm", &format!("{B_D}{B_HASANTA}{B_M}"))
            || self.cnv("DD", &format!("{B_DD}{B_HASANTA}{B_DD}"))
            || self.cnv("Dh", &B_DDH.to_string())
            || self.cnv("dh", &B_DH.to_string())
            || self.cnv("dg", &format!("{B_D}{B_HASANTA}{B_G}"))
            || self.cnv("dd", &format!("{B_D}{B_HASANTA}{B_D}"))
            || self.cnv("D", &B_DD.to_string())
            || self.cnv("d", &B_D.to_string())
        {
            return;
        }
    }

    fn g(&mut self) {
        if self.cnv("ghn", &format!("{B_GH}{B_HASANTA}{B_N}"))
            || self.cnv("Ghn", &format!("{B_GH}{B_HASANTA}{B_N}"))
            || self.cnv("gdh", &format!("{B_G}{B_HASANTA}{B_DH}"))
            || self.cnv("Gdh", &format!("{B_G}{B_HASANTA}{B_DH}"))
            || self.cnv("gN", &format!("{B_G}{B_HASANTA}{B_NN}"))
            || self.cnv("GN", &format!("{B_G}{B_HASANTA}{B_NN}"))
            || self.cnv("gn", &format!("{B_G}{B_HASANTA}{B_N}"))
            || self.cnv("Gn", &format!("{B_G}{B_HASANTA}{B_N}"))
            || self.cnv("gm", &format!("{B_G}{B_HASANTA}{B_M}"))
            || self.cnv("Gm", &format!("{B_G}{B_HASANTA}{B_M}"))
            || self.cnv("gl", &format!("{B_G}{B_HASANTA}{B_L}"))
            || self.cnv("Gl", &format!("{B_G}{B_HASANTA}{B_L}"))
            || self.cnv("gg", &format!("{B_J}{B_HASANTA}{B_NYA}"))
            || self.cnv("GG", &format!("{B_J}{B_HASANTA}{B_NYA}"))
            || self.cnv("Gg", &format!("{B_J}{B_HASANTA}{B_NYA}"))
            || self.cnv("gG", &format!("{B_J}{B_HASANTA}{B_NYA}"))
            || self.cnv("gh", &B_GH.to_string())
            || self.cnv("Gh", &B_GH.to_string())
            // gb/Gb conjuncts are commented out in the source.
            || self.cnv("g", &B_G.to_string())
            || self.cnv("G", &B_G.to_string())
        {
            return;
        }
    }

    fn h(&mut self) {
        if self.cnv("hN", &format!("{B_H}{B_HASANTA}{B_NN}"))
            || self.cnv("hn", &format!("{B_H}{B_HASANTA}{B_N}"))
            || self.cnv("hm", &format!("{B_H}{B_HASANTA}{B_M}"))
            || self.cnv("hl", &format!("{B_H}{B_HASANTA}{B_L}"))
            || self.cnv("h", &B_H.to_string())
        {
            return;
        }
    }

    fn j(&mut self) {
        if self.cnv("jjh", &format!("{B_J}{B_HASANTA}{B_JH}"))
            || self.cnv("jNG", &format!("{B_J}{B_HASANTA}{B_NYA}"))
            || self.cnv("jh", &B_JH.to_string())
            || self.cnv("jj", &format!("{B_J}{B_HASANTA}{B_J}"))
            || self.cnv("j", &B_J.to_string())
        {
            return;
        }
        if self.parser.enable_jo_nukta {
            if self.cnv("J", &format!("{B_J}{B_NUKTA}")) {
                return;
            }
        } else if self.cnv("J", &B_J.to_string()) {
            return;
        }
    }

    fn k(&mut self) {
        if self.cnv("kkhN", &format!("{B_K}{B_HASANTA}{B_SS}{B_HASANTA}{B_NN}"))
            || self.cnv("kShN", &format!("{B_K}{B_HASANTA}{B_SS}{B_HASANTA}{B_NN}"))
            || self.cnv("kkhm", &format!("{B_K}{B_HASANTA}{B_SS}{B_HASANTA}{B_M}"))
            || self.cnv("kShm", &format!("{B_K}{B_HASANTA}{B_SS}{B_HASANTA}{B_M}"))
            || self.cnv("kxN", &format!("{B_K}{B_HASANTA}{B_SS}{B_HASANTA}{B_NN}"))
            || self.cnv("kxm", &format!("{B_K}{B_HASANTA}{B_SS}{B_HASANTA}{B_M}"))
            || self.cnv("kkh", &format!("{B_K}{B_HASANTA}{B_SS}"))
            || self.cnv("kSh", &format!("{B_K}{B_HASANTA}{B_SS}"))
            || self.cnv("ksh", &format!("{B_K}{B_SH}"))
            || self.cnv("kx", &format!("{B_K}{B_HASANTA}{B_SS}"))
            || self.cnv("kk", &format!("{B_K}{B_HASANTA}{B_K}"))
            || self.cnv("kT", &format!("{B_K}{B_HASANTA}{B_TT}"))
            || self.cnv("kt", &format!("{B_K}{B_HASANTA}{B_T}"))
            || self.cnv("km", &format!("{B_K}{B_HASANTA}{B_M}"))
            || self.cnv("kl", &format!("{B_K}{B_HASANTA}{B_L}"))
            || self.cnv("ks", &format!("{B_K}{B_HASANTA}{B_S}"))
            || self.cnv("kh", &B_KH.to_string())
            || self.cnv("k", &B_K.to_string())
        {
            return;
        }
    }

    fn l(&mut self) {
        if self.cnv("lbh", &format!("{B_L}{B_HASANTA}{B_BH}"))
            || self.cnv("ldh", &format!("{B_L}{B_HASANTA}{B_DH}"))
            || self.cnv("lkh", &format!("{B_L}{B_KH}"))
            || self.cnv("lgh", &format!("{B_L}{B_GH}"))
            || self.cnv("lph", &format!("{B_L}{B_PH}"))
            || self.cnv("lk", &format!("{B_L}{B_HASANTA}{B_K}"))
            || self.cnv("lg", &format!("{B_L}{B_HASANTA}{B_G}"))
            || self.cnv("lT", &format!("{B_L}{B_HASANTA}{B_TT}"))
            || self.cnv("lD", &format!("{B_L}{B_HASANTA}{B_DD}"))
            || self.cnv("lp", &format!("{B_L}{B_HASANTA}{B_P}"))
            || self.cnv("lv", &format!("{B_L}{B_HASANTA}{B_BH}"))
            || self.cnv("lm", &format!("{B_L}{B_HASANTA}{B_M}"))
            || self.cnv("ll", &format!("{B_L}{B_HASANTA}{B_L}"))
            || self.cnv("lb", &format!("{B_L}{B_HASANTA}{B_B}"))
            || self.cnv("l", &B_L.to_string())
        {
            return;
        }
    }

    fn m(&mut self) {
        if self.cnv("mth", &format!("{B_M}{B_HASANTA}{B_TH}"))
            || self.cnv("mph", &format!("{B_M}{B_HASANTA}{B_PH}"))
            || self.cnv("mbh", &format!("{B_M}{B_HASANTA}{B_BH}"))
            || self.cnv("mpl", &format!("{B_M}{B_P}{B_HASANTA}{B_L}"))
            || self.cnv("mn", &format!("{B_M}{B_HASANTA}{B_N}"))
            || self.cnv("mp", &format!("{B_M}{B_HASANTA}{B_P}"))
            || self.cnv("mv", &format!("{B_M}{B_HASANTA}{B_BH}"))
            || self.cnv("mm", &format!("{B_M}{B_HASANTA}{B_M}"))
            || self.cnv("ml", &format!("{B_M}{B_HASANTA}{B_L}"))
            || self.cnv("mb", &format!("{B_M}{B_HASANTA}{B_B}"))
            || self.cnv("mf", &format!("{B_M}{B_HASANTA}{B_PH}"))
            || self.cnv("m", &B_M.to_string())
        {
            return;
        }
    }

    fn n(&mut self) {
        if self.cnv(
            "NgkSh",
            &format!("{B_NGA}{B_HASANTA}{B_K}{B_HASANTA}{B_SS}"),
        ) || self.cnv(
            "Ngkkh",
            &format!("{B_NGA}{B_HASANTA}{B_K}{B_HASANTA}{B_SS}"),
        ) || self.cnv("NGch", &format!("{B_NYA}{B_HASANTA}{B_CH}"))
            || self.cnv("Nggh", &format!("{B_NGA}{B_HASANTA}{B_GH}"))
            || self.cnv("Ngkh", &format!("{B_NGA}{B_HASANTA}{B_KH}"))
            || self.cnv("NGjh", &format!("{B_NYA}{B_HASANTA}{B_JH}"))
            || self.cnv("ngOU", &format!("{B_NGA}{B_HASANTA}{B_G}{B_OUKAR}"))
            || self.cnv("ngOI", &format!("{B_NGA}{B_HASANTA}{B_G}{B_OIKAR}"))
            || self.cnv("Ngkx", &format!("{B_NGA}{B_HASANTA}{B_K}{B_HASANTA}{B_SS}"))
            || self.cnv("NGc", &format!("{B_NYA}{B_HASANTA}{B_C}"))
            || self.cnv("nch", &format!("{B_NYA}{B_HASANTA}{B_CH}"))
            || self.cnv("njh", &format!("{B_NYA}{B_HASANTA}{B_JH}"))
            || self.cnv("ngh", &format!("{B_NGA}{B_HASANTA}{B_GH}"))
            || self.cnv("Ngk", &format!("{B_NGA}{B_HASANTA}{B_K}"))
            || self.cnv("Ngx", &format!("{B_NGA}{B_HASANTA}{B_SS}"))
            || self.cnv("Ngg", &format!("{B_NGA}{B_HASANTA}{B_G}"))
            || self.cnv("Ngm", &format!("{B_NGA}{B_HASANTA}{B_M}"))
            || self.cnv("NGj", &format!("{B_NYA}{B_HASANTA}{B_J}"))
            || self.cnv("ndh", &format!("{B_N}{B_HASANTA}{B_DH}"))
            || self.cnv("nTh", &format!("{B_N}{B_HASANTA}{B_TTH}"))
            || self.cnv("NTh", &format!("{B_NN}{B_HASANTA}{B_TTH}"))
            || self.cnv("nth", &format!("{B_N}{B_HASANTA}{B_TH}"))
            || self.cnv("nkh", &format!("{B_NGA}{B_HASANTA}{B_KH}"))
            || self.cnv("ngo", &format!("{B_NGA}{B_HASANTA}{B_G}"))
            || self.cnv("nga", &format!("{B_NGA}{B_HASANTA}{B_G}{B_AAKAR}"))
            || self.cnv("ngi", &format!("{B_NGA}{B_HASANTA}{B_G}{B_IKAR}"))
            || self.cnv("ngI", &format!("{B_NGA}{B_HASANTA}{B_G}{B_IIKAR}"))
            || self.cnv("ngu", &format!("{B_NGA}{B_HASANTA}{B_G}{B_UKAR}"))
            || self.cnv("ngU", &format!("{B_NGA}{B_HASANTA}{B_G}{B_UUKAR}"))
            || self.cnv("nge", &format!("{B_NGA}{B_HASANTA}{B_G}{B_EKAR}"))
            || self.cnv("ngO", &format!("{B_NGA}{B_HASANTA}{B_G}{B_OKAR}"))
            || self.cnv("NDh", &format!("{B_NN}{B_HASANTA}{B_DDH}"))
            || self.cnv("nsh", &format!("{B_N}{B_SH}"))
            || self.cnv("Ngr", &format!("{B_NGA}{B_R}"))
            || self.cnv("NGr", &format!("{B_NYA}{B_R}"))
            || self.cnv("ngr", &format!("{B_ANUSHAR}{B_R}"))
            || self.cnv("nj", &format!("{B_NYA}{B_HASANTA}{B_J}"))
            || self.cnv("Ng", &B_NGA.to_string())
            || self.cnv("NG", &B_NYA.to_string())
            || self.cnv("nk", &format!("{B_NGA}{B_HASANTA}{B_K}"))
            || self.cnv("ng", &B_ANUSHAR.to_string())
            || self.cnv("nn", &format!("{B_N}{B_HASANTA}{B_N}"))
            || self.cnv("NN", &format!("{B_NN}{B_HASANTA}{B_NN}"))
            || self.cnv("Nn", &format!("{B_NN}{B_HASANTA}{B_N}"))
            || self.cnv("nm", &format!("{B_N}{B_HASANTA}{B_M}"))
            || self.cnv("Nm", &format!("{B_NN}{B_HASANTA}{B_M}"))
            || self.cnv("nd", &format!("{B_N}{B_HASANTA}{B_D}"))
            || self.cnv("nT", &format!("{B_N}{B_HASANTA}{B_TT}"))
            || self.cnv("NT", &format!("{B_NN}{B_HASANTA}{B_TT}"))
            || self.cnv("nD", &format!("{B_N}{B_HASANTA}{B_DD}"))
            || self.cnv("ND", &format!("{B_NN}{B_HASANTA}{B_DD}"))
            || self.cnv("nt", &format!("{B_N}{B_HASANTA}{B_T}"))
            || self.cnv("ns", &format!("{B_N}{B_HASANTA}{B_S}"))
            || self.cnv("nc", &format!("{B_NYA}{B_HASANTA}{B_C}"))
            || self.cnv("n", &B_N.to_string())
            || self.cnv("N", &B_NN.to_string())
        {
            return;
        }
    }

    fn p(&mut self) {
        if self.cnv("phl", &format!("{B_PH}{B_HASANTA}{B_L}"))
            || self.cnv("pT", &format!("{B_P}{B_HASANTA}{B_TT}"))
            || self.cnv("pt", &format!("{B_P}{B_HASANTA}{B_T}"))
            || self.cnv("pn", &format!("{B_P}{B_HASANTA}{B_N}"))
            || self.cnv("pp", &format!("{B_P}{B_HASANTA}{B_P}"))
            || self.cnv("pl", &format!("{B_P}{B_HASANTA}{B_L}"))
            || self.cnv("ps", &format!("{B_P}{B_HASANTA}{B_S}"))
            || self.cnv("ph", &B_PH.to_string())
            || self.cnv("fl", &format!("{B_PH}{B_HASANTA}{B_L}"))
            || self.cnv("f", &B_PH.to_string())
            || self.cnv("p", &B_P.to_string())
        {
            return;
        }
    }

    fn s(&mut self) {
        if self.cnv("shch", &format!("{B_SH}{B_HASANTA}{B_CH}"))
            || self.cnv("ShTh", &format!("{B_SS}{B_HASANTA}{B_TTH}"))
            || self.cnv("Shph", &format!("{B_SS}{B_HASANTA}{B_PH}"))
            || self.cnv("Sch", &format!("{B_SH}{B_HASANTA}{B_CH}"))
            || self.cnv("skl", &format!("{B_S}{B_HASANTA}{B_K}{B_HASANTA}{B_L}"))
            || self.cnv("skh", &format!("{B_S}{B_HASANTA}{B_KH}"))
            || self.cnv("sth", &format!("{B_S}{B_HASANTA}{B_TH}"))
            || self.cnv("sph", &format!("{B_S}{B_HASANTA}{B_PH}"))
            || self.cnv("shc", &format!("{B_SH}{B_HASANTA}{B_C}"))
            || self.cnv("sht", &format!("{B_SH}{B_HASANTA}{B_T}"))
            || self.cnv("shn", &format!("{B_SH}{B_HASANTA}{B_N}"))
            || self.cnv("shm", &format!("{B_SH}{B_HASANTA}{B_M}"))
            || self.cnv("shl", &format!("{B_SH}{B_HASANTA}{B_L}"))
            || self.cnv("Shk", &format!("{B_SS}{B_HASANTA}{B_K}"))
            || self.cnv("ShT", &format!("{B_SS}{B_HASANTA}{B_TT}"))
            || self.cnv("ShN", &format!("{B_SS}{B_HASANTA}{B_NN}"))
            || self.cnv("Shp", &format!("{B_SS}{B_HASANTA}{B_P}"))
            || self.cnv("Shf", &format!("{B_SS}{B_HASANTA}{B_PH}"))
            || self.cnv("Shm", &format!("{B_SS}{B_HASANTA}{B_M}"))
            || self.cnv("spl", &format!("{B_S}{B_HASANTA}{B_P}{B_HASANTA}{B_L}"))
            || self.cnv("sk", &format!("{B_S}{B_HASANTA}{B_K}"))
            || self.cnv("Sc", &format!("{B_SH}{B_HASANTA}{B_C}"))
            || self.cnv("sT", &format!("{B_S}{B_HASANTA}{B_TT}"))
            || self.cnv("st", &format!("{B_S}{B_HASANTA}{B_T}"))
            || self.cnv("sn", &format!("{B_S}{B_HASANTA}{B_N}"))
            || self.cnv("sp", &format!("{B_S}{B_HASANTA}{B_P}"))
            || self.cnv("sf", &format!("{B_S}{B_HASANTA}{B_PH}"))
            || self.cnv("sm", &format!("{B_S}{B_HASANTA}{B_M}"))
            || self.cnv("sl", &format!("{B_S}{B_HASANTA}{B_L}"))
            || self.cnv("sh", &B_SH.to_string())
            || self.cnv("Sc", &format!("{B_SH}{B_HASANTA}{B_C}"))
            || self.cnv("St", &format!("{B_SH}{B_HASANTA}{B_T}"))
            || self.cnv("Sn", &format!("{B_SH}{B_HASANTA}{B_N}"))
            || self.cnv("Sm", &format!("{B_SH}{B_HASANTA}{B_M}"))
            || self.cnv("Sl", &format!("{B_SH}{B_HASANTA}{B_L}"))
            || self.cnv("Sh", &B_SS.to_string())
            || self.cnv("s", &B_S.to_string())
            || self.cnv("S", &B_SH.to_string())
        {
            return;
        }
    }

    fn t(&mut self) {
        if self.cnv("tth", &format!("{B_T}{B_HASANTA}{B_TH}"))
            || self.cnv("t``", &B_KHANDATTA.to_string())
            || self.cnv("TT", &format!("{B_TT}{B_HASANTA}{B_TT}"))
            || self.cnv("Tm", &format!("{B_TT}{B_HASANTA}{B_M}"))
            || self.cnv("Th", &B_TTH.to_string())
            || self.cnv("tn", &format!("{B_T}{B_HASANTA}{B_N}"))
            || self.cnv("tm", &format!("{B_T}{B_HASANTA}{B_M}"))
            || self.cnv("th", &B_TH.to_string())
            || self.cnv("tt", &format!("{B_T}{B_HASANTA}{B_T}"))
            || self.cnv("T", &B_TT.to_string())
            || self.cnv("t", &B_T.to_string())
        {
            return;
        }
    }

    fn r(&mut self) {
        if self.next_t_ex(1, 2) == "`" {
            if self.cnv("rri", &B_RRIKAR.to_string()) {
                return;
            }
        }
        if !self.is_consonant(self.prev_t()) {
            if self.cnv("rri", &B_RRI.to_string()) {
                return;
            }
        } else if self.begining() {
            if self.cnv("rri", &B_RRI.to_string()) {
                return;
            }
        } else if self.cnv("rri", &B_RRIKAR.to_string()) {
            return;
        }

        let nxt = self.next_t_ex(1, 1);
        let nxt_ch = nxt.chars().next().unwrap_or('\0');
        if !self.is_consonant(self.prev_t())
            && !self.is_vowel(nxt_ch)
            && nxt_ch != 'r'
            && !nxt.is_empty()
        {
            if self.cnv("rr", &format!("{B_R}{B_HASANTA}")) {
                return;
            }
        }

        if self.cnv("Rg", &format!("{B_RR}{B_HASANTA}{B_G}")) || self.cnv("Rh", &B_RRH.to_string())
        {
            return;
        }

        let prev = self.prev_t();
        if self.is_consonant(prev)
            && prev != 'r'
            && prev != 'y'
            && prev != 'w'
            && prev != 'x'
            && prev != 'Z'
        {
            if self.cnv("r", &format!("{B_HASANTA}{B_R}")) {
                return;
            }
        } else if self.cnv("r", &B_R.to_string()) {
            return;
        }

        if self.cnv("R", &B_RR.to_string()) {
            return;
        }
    }

    fn dot(&mut self) {
        if self.cnv("...", "...")
            || self.cnv(".`", ".")
            || self.cnv("..", &format!("{B_DARI}{B_DARI}"))
        {
            return;
        }
        if self.is_number(self.next_t()) {
            if self.cnv(".", ".") {
                return;
            }
        } else if self.cnv(".", &B_DARI.to_string()) {
            return;
        }
    }

    fn z_handling(&mut self) {
        if self.prev_t() == 'r' {
            let prev2 = self.prev_t_ex(2);
            if self.is_consonant(prev2)
                && prev2 != 'r'
                && prev2 != 'y'
                && prev2 != 'w'
                && prev2 != 'x'
            {
                self.add_rs_ex(&format!("{B_HASANTA}{B_Z}"), 1);
            } else {
                self.add_rs_ex(&format!("{ZWJ}{B_HASANTA}{B_Z}"), 1);
            }
        } else {
            self.add_rs_ex(&format!("{B_HASANTA}{B_Z}"), 1);
        }
    }

    fn y_handling(&mut self) {
        if !self.is_consonant(self.prev_t()) && !self.begining() {
            self.add_rs(B_Y);
        } else if self.begining() {
            self.add_rs_ex(&format!("{B_I}{B_Y}"), 1);
        } else if self.prev_t() == 'r' {
            let prev2 = self.prev_t_ex(2);
            if self.is_consonant(prev2)
                && prev2 != 'r'
                && prev2 != 'y'
                && prev2 != 'w'
                && prev2 != 'x'
            {
                self.add_rs_ex(&format!("{B_HASANTA}{B_Z}"), 1);
            } else {
                self.add_rs_ex(&format!("{ZWJ}{B_HASANTA}{B_Z}"), 1);
            }
        } else {
            self.add_rs_ex(&format!("{B_HASANTA}{B_Z}"), 1);
        }
    }

    fn w_handling(&mut self) {
        if self.begining() && self.is_vowel(self.next_t()) {
            self.add_rs_ex(&format!("{B_O}{B_Y}"), 1);
        } else if self.is_consonant(self.prev_t()) {
            self.add_rs_ex(&format!("{B_HASANTA}{B_B}"), 1);
        } else {
            self.add_rs(B_O);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn correct_case_preserves_listed_letters() {
        let p = PhoneticParser::avro();
        // Delphi CorrectCase("ODEr AMAr") -> "ODer amar"
        assert_eq!(p.correct_case("ODEr AMAr"), "ODer amar");
    }

    #[test]
    fn cut_text_splits_ignorable_punctuation() {
        let p = PhoneticParser::avro();
        let (s, m, e) = p.cut_text("ami!");
        assert_eq!(s, "");
        assert_eq!(m, "ami");
        assert_eq!(e, "!");
        let (s, m, e) = p.cut_text(".ami.");
        assert_eq!(s, ".");
        assert_eq!(m, "ami");
        assert_eq!(e, ".");
    }

    #[test]
    fn converts_vowels_and_conjuncts() {
        let p = PhoneticParser::avro();
        assert_eq!(p.convert("ami"), format!("{B_AA}{B_M}{B_IKAR}"));
        assert_eq!(p.convert("bdh"), format!("{B_B}{B_HASANTA}{B_DH}"));
        assert_eq!(p.convert("b"), format!("{B_B}"));
        assert_eq!(p.convert("t``"), format!("{B_KHANDATTA}"));
    }

    #[test]
    fn dead_key_vowel_forming() {
        let p = PhoneticParser::avro();
        assert_eq!(p.convert("ka"), format!("{B_K}{B_AAKAR}"));
        assert_eq!(p.convert("ki"), format!("{B_K}{B_IKAR}"));
        assert_eq!(p.convert("i"), format!("{B_I}"));
    }

    #[test]
    fn jo_nukta_gates_capital_j() {
        // Avro's EnableJoNukta registry default is 'NO' → Shift+J gives জ.
        // §engine-quirks.
        let p = PhoneticParser::avro();
        assert_eq!(p.convert("J"), format!("{B_J}"));
        let mut p = PhoneticParser::avro();
        p.with_jo_nukta(true);
        assert_eq!(p.convert("J"), format!("{B_J}{B_NUKTA}"));
    }

    #[test]
    fn reph_forms_from_double_r() {
        // Reph (`Cnv('rr', র+hasanta)`) guarded on NextTEx(1,1) reading the
        // char AFTER the `rr` pair. Regression pin for a next_t_ex off-by-one
        // that silently killed reph everywhere (§delphi-index).
        let p = PhoneticParser::avro();
        assert_eq!(p.convert("korrmo"), format!("{B_K}{B_R}{B_HASANTA}{B_M}"));
        assert_eq!(
            p.convert("korrma"),
            format!("{B_K}{B_R}{B_HASANTA}{B_M}{B_AAKAR}")
        );
        assert_eq!(p.convert("korrm"), format!("{B_K}{B_R}{B_HASANTA}{B_M}"));
        assert_eq!(p.convert("orrmo"), format!("{B_A}{B_R}{B_HASANTA}{B_M}"));
        // Guard cases: no following char, or consonant before `rr`, or a vowel
        // after `rr`, all correctly suppress the reph.
        assert_eq!(p.convert("rr"), format!("{B_R}{B_R}"));
        assert_eq!(p.convert("krr"), format!("{B_K}{B_HASANTA}{B_R}{B_R}"));
    }

    #[test]
    fn rri_backtick_forms_rrikar() {
        // `rri` + backtick → ৃ (RRIkar), via the next_t_ex(1, 2) backtick
        // lookahead. Regression pin (§delphi-index).
        let p = PhoneticParser::avro();
        assert_eq!(p.convert("rri`"), format!("{B_RRIKAR}"));
        assert_eq!(p.convert("krri`"), format!("{B_K}{B_RRIKAR}"));
        assert_eq!(p.convert("rri"), format!("{B_RRI}"));
    }

    #[test]
    fn diag_reported_bugs() {
        let p = PhoneticParser::avro();
        for input in [
            "jI", "j", "ji", "sTar", "sT", "rr", "krr", "rrk", "kri", "kar", "s", "st", "ST", "TT",
            "bI", "kI", "nI", "rri", "krri",
        ] {
            println!("DIAG {:<8} -> [{}]", input, p.convert(input));
        }
        for input in [
            "!@#$%^&*()",
            "1234567890",
            "!@#$%^&*() !@#$%^&*()",
            "kemon!",
            "kemon!",
            "!",
            "@",
            "#",
            "%",
            "&",
            "*",
            "(",
            ")",
        ] {
            let out = p.convert(input);
            println!(
                "DIAG_SYMS {:<20} -> len={} [{}] chars=[{}]",
                input,
                out.chars().count(),
                out,
                out.chars()
                    .map(|c| format!("U+{:04X}", c as u32))
                    .collect::<Vec<_>>()
                    .join(" ")
            );
        }
    }

    // Hand-derived from clsEnglishToBangla.pas guarded branches NOT covered by
    // delphi_oracle.rs (which expands only bare Cnv chains); constants avoid
    // typed-literal NFC ambiguity (§bangla-nfc).
    #[test]
    fn guarded_branches_match_delphi() {
        let p = PhoneticParser::avro();
        let cases: Vec<(&str, String)> = vec![
            // a/A vowel (clsEnglishToBangla.pas:792-804)
            ("a", format!("{B_AA}")),
            ("ka", format!("{B_K}{B_AAKAR}")),
            ("a`", format!("{B_AAKAR}")),
            ("aa", format!("{B_AA}{B_AA}")),
            ("ba", format!("{B_B}{B_AAKAR}")),
            ("aZ", format!("{B_A}{B_HASANTA}{B_Z}{B_AAKAR}")),
            // i/I/u/U (806-836)
            ("i", format!("{B_I}")),
            ("ki", format!("{B_K}{B_IKAR}")),
            ("i`", format!("{B_IKAR}")),
            ("kI", format!("{B_K}{B_IIKAR}")),
            ("I`", format!("{B_IIKAR}")),
            ("u", format!("{B_U}")),
            ("ku", format!("{B_K}{B_UKAR}")),
            ("u`", format!("{B_UKAR}")),
            ("kU", format!("{B_K}{B_UUKAR}")),
            // e/E (839-855)
            ("e", format!("{B_E}")),
            ("ee", format!("{B_II}")),
            ("ke", format!("{B_K}{B_EKAR}")),
            ("kee", format!("{B_K}{B_IIKAR}")),
            ("e`", format!("{B_EKAR}")),
            // O / smallO (1129-1157, 1361-1385)
            ("O", format!("{B_O}")),
            ("kO", format!("{B_K}{B_OKAR}")),
            ("OI", format!("{B_OI}")),
            ("kOI", format!("{B_K}{B_OIKAR}")),
            ("OU", format!("{B_OU}")),
            ("kOU", format!("{B_K}{B_OUKAR}")),
            ("o", format!("{B_A}")),
            ("oo", format!("{B_U}")),
            ("ko", format!("{B_K}")),
            ("koo", format!("{B_K}{B_UKAR}")),
            ("bo", format!("{B_B}")),
            // Z / y jo-fola + ZWJ (886-923)
            ("Z", format!("{B_HASANTA}{B_Z}")),
            ("kZ", format!("{B_K}{B_HASANTA}{B_Z}")),
            ("rZ", format!("{B_R}{ZWJ}{B_HASANTA}{B_Z}")),
            ("krZ", format!("{B_K}{B_HASANTA}{B_R}{B_HASANTA}{B_Z}")),
            ("y", format!("{B_I}{B_Y}")),
            ("ky", format!("{B_K}{B_HASANTA}{B_Z}")),
            ("ry", format!("{B_R}{ZWJ}{B_HASANTA}{B_Z}")),
            ("kry", format!("{B_K}{B_HASANTA}{B_R}{B_HASANTA}{B_Z}")),
            // w / x / q / z (927-941, 884)
            ("w", format!("{B_O}")),
            ("kw", format!("{B_K}{B_HASANTA}{B_B}")),
            ("wa", format!("{B_O}{B_Y}{B_AAKAR}")),
            ("x", format!("{B_E}{B_K}{B_HASANTA}{B_S}")),
            ("kx", format!("{B_K}{B_HASANTA}{B_SS}")),
            ("q", format!("{B_K}")),
            ("z", format!("{B_Z}")),
            // symbols — ':' family is an INTENTIONAL DIVERGENCE (2026-10-31,
            // user directive): bare ':' → literal colon, ':`'/'H' → bisharga.
            (":", ":".to_string()),
            (":`", format!("{B_BISHARGA}")),
            ("H", format!("{B_BISHARGA}")),
            ("dH", format!("{B_D}{B_BISHARGA}")),
            ("aH", format!("{B_AA}{B_BISHARGA}")),
            ("h", format!("{B_H}")),
            ("dh", format!("{B_DH}")),
            ("^", format!("{B_CHANDRA}")),
            ("^`", "^".to_string()),
            (",", ",".to_string()),
            (",,", format!("{B_HASANTA}{ZWNJ}")),
            ("$", format!("{B_TAKA}")),
            // Dot decimal branch (514-520)
            (".5", format!(".{B_5}")),
            ("k.5", format!("{B_K}.{B_5}")),
            ("k.m", format!("{B_K}{B_DARI}{B_M}")),
        ];
        let mut bad = Vec::new();
        for (input, expected) in &cases {
            let actual = p.convert(input);
            if &actual != expected {
                bad.push(format!(
                    "{:?}: expected {}, got {}",
                    input,
                    expected
                        .chars()
                        .map(|c| format!("U+{:04X}", c as u32))
                        .collect::<Vec<_>>()
                        .join(" "),
                    actual
                        .chars()
                        .map(|c| format!("U+{:04X}", c as u32))
                        .collect::<Vec<_>>()
                        .join(" ")
                ));
            }
        }
        assert!(
            bad.is_empty(),
            "{} guarded-branch mismatches:\n{}",
            bad.len(),
            bad.join("\n")
        );
    }
}

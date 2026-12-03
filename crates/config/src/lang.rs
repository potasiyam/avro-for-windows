//! UI language for the settings hosts (En/Bn), persisted as REG_SZ `UiLang`
//! ("en"/"bn"). Shared so every host and string-producing probe agrees on
//! one type.

/// The settings-window display language.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Lang {
    #[default]
    En,
    Bn,
}

impl Lang {
    /// Registry/storage tag.
    pub fn tag(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Bn => "bn",
        }
    }

    /// Parse a stored tag; anything unknown falls back to English.
    pub fn from_tag(tag: &str) -> Self {
        if tag.trim().eq_ignore_ascii_case("bn") {
            Lang::Bn
        } else {
            Lang::En
        }
    }

    /// Map ASCII digits to the Bengali numerals for the Bangla UI. Bangla
    /// text reads naturally with its own digits (Windows' bn language pack
    /// does the same); paths and technical codes stay ASCII at the call
    /// sites that want them.
    pub fn digits(self, s: &str) -> String {
        match self {
            Lang::En => s.to_string(),
            Lang::Bn => s
                .chars()
                .map(|c| match c {
                    '0' => '০',
                    '1' => '১',
                    '2' => '২',
                    '3' => '৩',
                    '4' => '৪',
                    '5' => '৫',
                    '6' => '৬',
                    '7' => '৭',
                    '8' => '৮',
                    '9' => '৯',
                    other => other,
                })
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tag_round_trip() {
        for l in [Lang::En, Lang::Bn] {
            assert_eq!(Lang::from_tag(l.tag()), l);
        }
        // Unknown/absent tags fall back to English.
        assert_eq!(Lang::from_tag(""), Lang::En);
        assert_eq!(Lang::from_tag("bogus"), Lang::En);
        assert_eq!(Lang::from_tag("BN"), Lang::Bn);
    }

    #[test]
    fn digits_map_only_in_bangla() {
        assert_eq!(Lang::En.digits("1,248"), "1,248");
        assert_eq!(Lang::Bn.digits("1,248"), "১,২৪৮");
        // Non-digits ride through untouched.
        assert_eq!(Lang::Bn.digits("a.b"), "a.b");
    }
}

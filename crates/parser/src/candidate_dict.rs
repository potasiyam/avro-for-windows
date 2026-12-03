//! Candidate-dict persistence (`CandidateOptions.dat`), ported from
//! `clsE2BCharBased.pas` `LoadCandidateOptions` (:452-485) and
//! `SaveCandidateOptions` (:1508-1532): one `English Bangla` line per
//! remembered manual choice; index 0 is a skipped header comment.

use std::collections::HashMap;

/// Parse `CandidateOptions.dat` contents. Delphi iterates `for I := 1` (the
/// header line is always skipped), splits each trimmed line on the FIRST
/// space, later wins. Blank lines skipped; a no-space line is skipped
/// (defensive — it carries no value).
pub fn parse_candidate_options(text: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for (i, line) in text.lines().enumerate() {
        if i == 0 {
            continue;
        }
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        if let Some(p) = t.find(' ') {
            map.insert(t[..p].to_string(), t[p + 1..].to_string());
        }
    }
    map
}

/// Render the file body: fixed header line (classic checks it on load — keep
/// byte-identical) + one `English Bangla` line per entry, sorted by the
/// English key so the file is diff-stable across saves.
pub fn render_candidate_options(map: &HashMap<String, String>) -> String {
    let mut out =
        String::from("// Avro Phonetic Candidate Selection Options (Do not remove this line)\n");
    let mut entries: Vec<(&String, &String)> = map.iter().collect();
    entries.sort_by(|a, b| a.0.cmp(b.0));
    for (en, bn) in entries {
        out.push_str(en);
        out.push(' ');
        out.push_str(bn);
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEADER: &str = "// Avro Phonetic Candidate Selection Options (Do not remove this line)";

    #[test]
    fn parse_skips_header_and_later_wins() {
        let text = format!(
            "{HEADER}\nami \u{0986}\u{09ae}\u{09bf}\n\nkar \u{0995}\u{09be}\u{09b0}\nami \u{0986}\u{09ae}\u{09bf}\u{0988}\n"
        );
        let map = parse_candidate_options(&text);
        assert_eq!(map.len(), 2);
        assert_eq!(map["ami"], "\u{0986}\u{09ae}\u{09bf}\u{0988}", "later wins");
        assert_eq!(map["kar"], "\u{0995}\u{09be}\u{09b0}");
    }

    #[test]
    fn parse_splits_on_first_space_only() {
        let text = format!("{HEADER}\nbhaier \u{09ad}\u{09be}\u{0987}\u{09df}\u{9c7}\u{09b0} x\n");
        let map = parse_candidate_options(&text);
        assert_eq!(
            map["bhaier"],
            "\u{09ad}\u{09be}\u{0987}\u{09df}\u{9c7}\u{09b0} x"
        );
    }

    #[test]
    fn roundtrip_preserves_entries_and_header() {
        let mut map = HashMap::new();
        map.insert(
            "abduloo".to_string(),
            "\u{0986}\u{09ac}\u{09cd}\u{09a6}\u{9c1}\u{09b2}\u{0993}".to_string(),
        );
        let rendered = render_candidate_options(&map);
        assert!(rendered.starts_with(HEADER));
        let back = parse_candidate_options(&rendered);
        assert_eq!(back, map);
    }
}

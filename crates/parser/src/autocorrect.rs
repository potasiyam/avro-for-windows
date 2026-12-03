//! Autocorrect dictionary loader, ported from Avro's `uAutoCorrect.pas`
//! (MPL-2.0). The dict feeds [`PhoneticParser`](crate::PhoneticParser)'s
//! `dict` global: `key value` lines split on the first space, `/` comment
//! lines and blanks skipped.

use std::collections::HashMap;

/// In-memory autocorrect map: English word -> Bangla correction.
#[derive(Debug, Clone, Default)]
pub struct Autocorrect {
    entries: HashMap<String, String>,
}

impl Autocorrect {
    /// Empty dictionary (autocorrect effectively inert).
    pub fn empty() -> Self {
        Self::default()
    }

    /// Port of `LoadDict`: read the file, keep every non-comment, non-blank
    /// line split on the first space. Returns an empty dict on I/O failure
    /// (Avro shows a message box; the engine just has nothing to correct).
    pub fn load(path: &std::path::Path) -> Self {
        let content = std::fs::read_to_string(path).unwrap_or_default();
        Self::parse(&content)
    }

    /// Parse `autodict.dct` content directly (unit-testable).
    pub fn parse(content: &str) -> Self {
        let mut entries = HashMap::new();
        for raw in content.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('/') {
                continue;
            }
            if let Some((key, value)) = line.split_once(' ') {
                entries.insert(key.to_string(), value.to_string());
            }
        }
        Self { entries }
    }

    /// Borrow the underlying map (for `PhoneticParser::with_autocorrect`).
    pub fn map(&self) -> &HashMap<String, String> {
        &self.entries
    }

    /// Merge another dictionary into this one (user entries win — user.dict
    /// overrides the bundled autodict.dct).
    pub fn merge(&mut self, other: &Autocorrect) {
        for (k, v) in &other.entries {
            self.entries.insert(k.clone(), v.clone());
        }
    }

    /// Exact whole-word lookup.
    pub fn apply(&self, word: &str) -> Option<&str> {
        self.entries.get(word).map(|s| s.as_str())
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_comment_lines_and_blanks() {
        let d = Autocorrect::parse("/ comment line\n\nami আমার\n\n// another\nfoo বার\n");
        assert_eq!(d.apply("ami"), Some("আমার"));
        assert_eq!(d.apply("foo"), Some("বার"));
        assert_eq!(d.map().len(), 2);
    }

    #[test]
    fn split_on_first_space_keeps_value_spaces() {
        let d = Autocorrect::parse("kono কিছু একটা\n");
        assert_eq!(d.apply("kono"), Some("কিছু একটা"));
    }

    #[test]
    fn missing_file_loads_empty() {
        let d = Autocorrect::load(std::path::Path::new("C:\\no\\such\\autodict.dct"));
        assert!(d.is_empty());
    }

    #[test]
    fn merge_user_dict_overrides_builtin() {
        let mut d = Autocorrect::parse("ami আমি\nkono কিছু\n");
        let user = Autocorrect::parse("ami আমার\nnewword নতুন\n");
        d.merge(&user);
        // User value wins for the shared key; keys from both dicts survive.
        assert_eq!(d.apply("ami"), Some("আমার"));
        assert_eq!(d.apply("kono"), Some("কিছু"));
        assert_eq!(d.apply("newword"), Some("নতুন"));
        assert_eq!(d.map().len(), 3);
    }
}

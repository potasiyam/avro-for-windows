//! User-dictionary editor: read/write/edit `%APPDATA%\AvroKeyboard\user.dict`.
//! Format matches the parser's autocorrect dict (`crates/parser/src/
//! autocorrect.rs`): one `key value` pair per line, `/` comments and blanks
//! skipped — the user dict stays interchangeable with `autodict.dct`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Directory under `%APPDATA%` that holds `user.dict`.
pub const DATA_DIR: &str = "AvroKeyboard";
pub const FILE_NAME: &str = "user.dict";

/// Resolve `%APPDATA%\AvroKeyboard\user.dict`.
pub fn user_dict_path() -> PathBuf {
    let base = std::env::var("APPDATA").unwrap_or_default();
    let mut p = PathBuf::from(base);
    p.push(DATA_DIR);
    p.push(FILE_NAME);
    p
}

/// The in-memory user dictionary: english word -> Bangla correction, in file
/// insertion order (kept distinct from the engine's `HashMap` because the GUI
/// needs an ordered, editable list).
#[derive(Debug, Default, Clone)]
pub struct UserDict {
    entries: Vec<(String, String)>,
}

impl UserDict {
    pub fn empty() -> Self {
        Self::default()
    }

    /// Load from `path` (fall back to `user_dict_path()` if `None`).
    pub fn load(path: Option<&Path>) -> Self {
        let p = match path {
            Some(p) => p.to_path_buf(),
            None => user_dict_path(),
        };
        let content = std::fs::read_to_string(p).unwrap_or_default();
        Self::parse(&content)
    }

    /// Parse the on-disk format (`key value`, `/` comments, blanks) preserving
    /// order, last-write-wins per key.
    pub fn parse(content: &str) -> Self {
        let mut entries: Vec<(String, String)> = Vec::new();
        let mut seen: HashMap<&str, usize> = HashMap::new();
        for raw in content.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('/') {
                continue;
            }
            if let Some((key, value)) = line.split_once(' ') {
                if let Some(&idx) = seen.get(key) {
                    entries[idx].1 = value.to_string();
                } else {
                    seen.insert(key, entries.len());
                    entries.push((key.to_string(), value.to_string()));
                }
            }
        }
        Self { entries }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Iterate in stored order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.entries.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }

    /// Add or replace a key. Returns true if it was an insert, false if replace.
    pub fn upsert(&mut self, key: &str, value: &str) -> bool {
        for (k, v) in self.entries.iter_mut() {
            if k == key {
                *v = value.to_string();
                return false;
            }
        }
        self.entries.push((key.to_string(), value.to_string()));
        true
    }

    /// Remove a key (by exact key). Returns true if removed.
    pub fn remove(&mut self, key: &str) -> bool {
        let before = self.entries.len();
        self.entries.retain(|(k, _)| k != key);
        self.entries.len() != before
    }

    /// Serialize to the on-disk `key value\n` format.
    pub fn to_string(&self) -> String {
        let mut out = String::new();
        for (k, v) in &self.entries {
            out.push_str(k);
            out.push(' ');
            out.push_str(v);
            out.push('\n');
        }
        out
    }

    /// Merge another dict in (F15 import path): upsert every entry.
    /// Returns `(inserted, updated)`.
    pub fn import_merge(&mut self, other: &UserDict) -> (usize, usize) {
        let mut added = 0;
        let mut updated = 0;
        for (k, v) in other.iter() {
            if self.upsert(k, v) {
                added += 1;
            } else {
                updated += 1;
            }
        }
        (added, updated)
    }

    /// Write to path (or `user_dict_path()`). Creates parent dirs.
    pub fn save(&self, path: Option<&Path>) -> std::io::Result<()> {
        let p = match path {
            Some(p) => p.to_path_buf(),
            None => user_dict_path(),
        };
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(p, self.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_file(content: &str) -> PathBuf {
        let dir = std::env::temp_dir().join("avro_user_dict_test");
        let _ = std::fs::create_dir_all(&dir);
        let p = dir.join("user.dict");
        std::fs::write(&p, content).unwrap();
        p
    }

    #[test]
    fn parses_dict_format_with_comments() {
        let d = UserDict::parse("/ header\n\nami আমার\n\n// another\nkono কিছু একটা\n");
        assert_eq!(d.len(), 2);
        let mut it = d.iter();
        let (k1, v1) = it.next().unwrap();
        assert_eq!((k1, v1), ("ami", "আমার"));
        let (k2, v2) = it.next().unwrap();
        assert_eq!((k2, v2), ("kono", "কিছু একটা"));
    }

    #[test]
    fn split_on_first_space_keeps_value_spaces() {
        let d = UserDict::parse("kono কিছু একটা\n");
        assert_eq!(d.iter().next().unwrap().1, "কিছু একটা");
    }

    #[test]
    fn upsert_adds_then_replaces() {
        let mut d = UserDict::empty();
        assert!(d.upsert("ami", "আমি"));
        assert!(!d.upsert("ami", "আমার"));
        assert_eq!(d.len(), 1);
        assert_eq!(d.iter().next().unwrap().1, "আমার");
    }

    #[test]
    fn remove_only_exact_key() {
        let mut d = UserDict::empty();
        d.upsert("ami", "আমি");
        d.upsert("amra", "আমরা");
        assert!(d.remove("ami"));
        assert!(!d.remove("ami"));
        assert_eq!(d.len(), 1);
    }

    #[test]
    fn roundtrips_through_disk() {
        let p = tmp_path("roundtrip");
        let _ = std::fs::remove_file(&p);
        let mut d = UserDict::empty();
        d.upsert("ami", "আমি");
        d.upsert("o", "ও");
        d.save(Some(&p)).unwrap();
        let loaded = UserDict::load(Some(&p));
        assert_eq!(loaded.len(), 2);
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn import_merge_counts_inserts_and_updates() {
        let mut base = UserDict::parse("ami আমি\ntumi তুমি\n");
        let incoming = UserDict::parse("ami আমার\nnotun নতুন\n");
        let (added, updated) = base.import_merge(&incoming);
        assert_eq!((added, updated), (1, 1));
        assert_eq!(base.len(), 3);
        // Import wins on conflict.
        assert_eq!(base.iter().find(|(k, _)| *k == "ami").unwrap().1, "আমার");
    }

    fn tmp_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("avro_dict_{}_{}", name, std::process::id()))
    }
}

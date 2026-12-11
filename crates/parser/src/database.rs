//! Word database access over Avro's `Database.db3` (MPL-2.0 data), ported
//! from `uDBase.pas`. One table per initial phoneme (47 tables, a single
//! `Words` column) plus a `Suffix` table with `English, Bangla` columns.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use rusqlite::Connection;

/// The 47 phoneme tables Avro loads in `LoadWordDatabase` (47
/// `LoadOneDatabase` call sites, `uDBase.pas:387-434`; the DB also carries a
/// 48th table, `Suffix`). Audit #118 corrected "46" here.
pub const PHONEME_TABLES: &[&str] = &[
    "A",
    "AA",
    "I",
    "II",
    "U",
    "UU",
    "RRI",
    "E",
    "OI",
    "O",
    "OU",
    "B",
    "BH",
    "C",
    "CH",
    "D",
    "Dd",
    "Dh",
    "Ddh",
    "G",
    "Gh",
    "H",
    "J",
    "Jh",
    "K",
    "Kh",
    "L",
    "M",
    "N",
    "NN",
    "NGA",
    "NYA",
    "P",
    "Ph",
    "R",
    "Rr",
    "Rrh",
    "S",
    "Sh",
    "Ss",
    "T",
    "TT",
    "TH",
    "TTH",
    "Y",
    "Z",
    "Khandatta",
];

/// Keep table names safe against SQL injection from user keystrokes: only the
/// real phoneme tables are ever queried.
fn validate_table(name: &str) -> Option<&'static str> {
    PHONEME_TABLES
        .iter()
        .find(|t| t.eq_ignore_ascii_case(name))
        .copied()
}

/// Why opening the word database failed. `open()` still flattens this to
/// `Option` for callers that only care "is it usable", but the shell-search
/// lane logs the distinction — a missing install payload and a corrupt DB are
/// very different support cases.
#[derive(Debug)]
pub enum OpenError {
    /// The file does not exist (or is not a file) at the given path.
    Missing,
    /// The file exists but cannot be read as a SQLite database.
    Corrupt(rusqlite::Error),
}

#[derive(Clone)]
pub struct WordDb {
    /// Shared connection: `rusqlite::Connection` is `Send` but not `Sync`, so
    /// `Arc<Mutex<_>>` makes a cloned handle reuse the SAME connection and
    /// keeps `WordDb` itself `Send + Sync` (the shell-search provider stores
    /// one and clones it per query instead of reopening the file each time).
    conn: Arc<Mutex<Connection>>,
    /// Canonical path — the cache key, so every `WordDb` on the same file in
    /// this process shares one bucket copy (Delphi loads the word lists once
    /// per process into the `uDBase` globals).
    path: PathBuf,
}

/// Process-wide bucket cache: DB path → (table → words), the lazy equivalent
/// of Delphi's once-per-process `LoadWords` globals. Each temp DB gets a
/// unique path, so tests stay hermetic.
type TableWords = HashMap<&'static str, Arc<Vec<String>>>;
type BucketCache = Mutex<HashMap<PathBuf, TableWords>>;

fn buckets_cache() -> &'static BucketCache {
    static CACHE: OnceLock<BucketCache> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

impl WordDb {
    /// Open the database file, distinguishing a missing file from one that
    /// exists but is not a readable SQLite DB. The schema probe is what turns
    /// a garbage/truncated file into `Corrupt` (SQLite opens non-DB files
    /// lazily, so `Connection::open` alone would accept them).
    pub fn try_open(path: &Path) -> Result<Self, OpenError> {
        if !path.is_file() {
            return Err(OpenError::Missing);
        }
        let conn = Connection::open(path).map_err(OpenError::Corrupt)?;
        conn.query_row("SELECT count(*) FROM sqlite_master", [], |row| {
            row.get::<_, i64>(0)
        })
        .map_err(OpenError::Corrupt)?;
        let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            path,
        })
    }

    /// Open the database file. Returns None if unavailable (use
    /// [`WordDb::try_open`] when the missing/corrupt distinction matters).
    pub fn open(path: &Path) -> Option<Self> {
        Self::try_open(path).ok()
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Port of `LoadOneDatabase`: `SELECT Words FROM <table>` in DB order.
    /// Unknown tables yield an empty list.
    pub fn words(&self, phoneme: &str) -> Vec<String> {
        let table = match validate_table(phoneme) {
            Some(t) => t,
            None => return Vec::new(),
        };
        let mut out = Vec::new();
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        if let Ok(mut stmt) = conn.prepare(&format!("SELECT Words FROM \"{table}\"")) {
            if let Ok(rows) = stmt.query_map([], |row| row.get::<_, String>(0)) {
                out.extend(rows.flatten());
            }
        }
        out
    }

    /// `words()` behind the process-shared bucket cache — the per-keystroke
    /// read path. Snapshotted on first load per table, canonicalized through
    /// the Bengali closure (§bangla-nfc); the bundled DB is immutable, so
    /// there is no invalidation.
    pub fn words_cached(&self, phoneme: &str) -> Arc<Vec<String>> {
        let Some(table) = validate_table(phoneme) else {
            return Arc::new(Vec::new());
        };
        // Poison-tolerant like phonetic_search.rs's caches: this runs
        // in-proc inside every TSF host — a panic elsewhere while holding
        // the lock must not crash every subsequent keystroke.
        let mut cache = buckets_cache().lock().unwrap_or_else(|e| e.into_inner());
        let entry = cache.entry(self.path.clone()).or_default();
        if let Some(words) = entry.get(table) {
            return words.clone();
        }
        let words: Arc<Vec<String>> = Arc::new(
            self.words(table)
                .iter()
                .map(|w| crate::bangla::canonicalize_bengali(w))
                .collect(),
        );
        entry.insert(table, words.clone());
        words
    }

    /// Port of `LoadSuffix`: `SELECT English, Bangla FROM Suffix;`.
    pub fn suffix(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        if let Ok(mut stmt) = conn.prepare("SELECT English, Bangla FROM Suffix;") {
            if let Ok(rows) = stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            }) {
                out.extend(rows.flatten());
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_real_phoneme_tables_are_queryable() {
        assert_eq!(validate_table("AA"), Some("AA"));
        assert_eq!(validate_table("aa"), Some("AA"));
        assert_eq!(validate_table("Khandatta"), Some("Khandatta"));
        assert_eq!(validate_table("DROP TABLE Words"), None);
    }

    /// `words_cached` runs on every keystroke inside every TSF host —
    /// a poisoned cache lock (a panic elsewhere while holding it) must
    /// degrade to recovery, not crash the host process per keystroke
    /// (same policy as phonetic_search.rs's `compile_with_survives_poisoned_lock`).
    #[test]
    fn words_cached_survives_poisoned_lock() {
        let path = std::env::temp_dir().join(format!(
            "avro_worddb_poison_{}_{}.db3",
            std::process::id(),
            line!()
        ));
        let _ = std::fs::remove_file(&path);
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch("CREATE TABLE \"AA\" (Words TEXT);")
            .unwrap();
        conn.execute(
            "INSERT INTO \"AA\" (Words) VALUES ('আ')",
            rusqlite::params![],
        )
        .unwrap();
        drop(conn);
        let db = WordDb::open(&path).unwrap();

        std::panic::catch_unwind(|| {
            // Poison the process-wide lock; the unique path above keeps the
            // cache entry from colliding with other tests.
            let _guard = buckets_cache().lock().unwrap();
            panic!("intentional poison");
        })
        .expect_err("inner panic must run");

        // The next lock must recover and serve the bucket, not propagate
        // the poison as a per-keystroke panic.
        assert_eq!(db.words_cached("AA").as_slice(), ["আ"]);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn words_cached_snapshots_and_shares_across_handles() {
        let path = std::env::temp_dir().join(format!(
            "avro_worddb_cache_{}_{}.db3",
            std::process::id(),
            line!()
        ));
        let _ = std::fs::remove_file(&path);
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch("CREATE TABLE \"K\" (Words TEXT);")
            .unwrap();
        conn.execute(
            "INSERT INTO \"K\" (Words) VALUES ('ক')",
            rusqlite::params![],
        )
        .unwrap();
        drop(conn);

        let a = WordDb::open(&path).unwrap();
        assert_eq!(a.words_cached("K").as_slice(), ["ক"]);

        // Same file opened again → the process-shared entry, and a snapshot:
        // later inserts through a new connection are NOT visible via the cache.
        let writer = Connection::open(&path).unwrap();
        writer
            .execute(
                "INSERT INTO \"K\" (Words) VALUES ('খ')",
                rusqlite::params![],
            )
            .unwrap();
        drop(writer);

        let b = WordDb::open(&path).unwrap();
        assert_eq!(b.words_cached("K").as_slice(), ["ক"], "cache must snapshot");
        assert_eq!(b.words("K"), ["ক", "খ"], "uncached read sees fresh rows");

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn try_open_distinguishes_missing_from_corrupt() {
        let dir = std::env::temp_dir().join(format!(
            "avro_worddb_open_{}_{}",
            std::process::id(),
            line!()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let missing = dir.join("missing.db3");
        assert!(matches!(
            WordDb::try_open(&missing),
            Err(OpenError::Missing)
        ));

        let corrupt = dir.join("corrupt.db3");
        std::fs::write(&corrupt, b"not a sqlite database at all").unwrap();
        assert!(matches!(
            WordDb::try_open(&corrupt),
            Err(OpenError::Corrupt(_))
        ));

        let valid = dir.join("valid.db3");
        let conn = Connection::open(&valid).unwrap();
        conn.execute_batch("CREATE TABLE \"K\" (Words TEXT);")
            .unwrap();
        drop(conn);
        assert!(WordDb::try_open(&valid).is_ok());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn clone_shares_the_connection() {
        let path = std::env::temp_dir().join(format!(
            "avro_worddb_clone_{}_{}.db3",
            std::process::id(),
            line!()
        ));
        let _ = std::fs::remove_file(&path);
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch("CREATE TABLE \"K\" (Words TEXT);")
            .unwrap();
        conn.execute(
            "INSERT INTO \"K\" (Words) VALUES ('ক')",
            rusqlite::params![],
        )
        .unwrap();
        drop(conn);

        let db = WordDb::open(&path).unwrap();
        let clone = db.clone();
        assert_eq!(clone.words("K"), ["ক"]);
        assert_eq!(db.path(), clone.path());

        let _ = std::fs::remove_file(&path);
    }
}

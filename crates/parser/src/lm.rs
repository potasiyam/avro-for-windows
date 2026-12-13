//! Word-level n-gram language model over `fst` blobs in `data/lm/` (built by
//! `tools/build_lm`; keys are BANGLA in canonical form): `unigram.fst` =
//! word→count, optional `bigram.fst` = `prev SEP cand`→count, `succ.fst` =
//! byte-sorted successor keys, range-scanned in descending-count order.

use std::path::{Path, PathBuf};

use fst::{IntoStreamer, Streamer};

/// Field separator inside multi-word fst keys (private-use char, never
/// part of a Bengali token).
const SEP: char = '\u{1F}';

pub trait LanguageModel {
    fn unigram(&self, w: &str) -> u32;
    fn bigram(&self, prev: &str, w: &str) -> u32;
    /// Top-`k` successors of the committed context (currently the last
    /// committed word). Empty when the context is empty or unknown.
    fn successors(&self, ctx: &[&str], k: usize) -> Vec<String>;
}

/// The inert model: zeros and empty lists. Any feature gated on an LM
/// behaves exactly as the classic baseline when fed a `NoLm`.
pub struct NoLm;

impl LanguageModel for NoLm {
    fn unigram(&self, _w: &str) -> u32 {
        0
    }
    fn bigram(&self, _prev: &str, _w: &str) -> u32 {
        0
    }
    fn successors(&self, _ctx: &[&str], _k: usize) -> Vec<String> {
        Vec::new()
    }
}

/// mmap-backed model over the pack blobs. `bigram` is optional (the lite
/// pack ships without it; a missing bigram degrades exactly like `NoLm` —
/// zero context term — while unigram rank/completion/prediction keep
/// working). Any other missing/unreadable blob → `None` → caller falls back
/// to [`NoLm`]. Page-cache-shared mappings keep per-process RSS ~0 until
/// touched.
pub struct FstLm {
    unigram: fst::Map<memmap2::Mmap>,
    bigram: Option<fst::Map<memmap2::Mmap>>,
    succ: fst::Set<memmap2::Mmap>,
}

impl FstLm {
    pub fn open(dir: &Path) -> Option<Self> {
        fn mmap(path: PathBuf) -> Option<memmap2::Mmap> {
            let mut opts = std::fs::OpenOptions::new();
            opts.read(true);
            // The pack lives in user-writable %APPDATA%. Without an explicit
            // share mode the file stays writable/truncatable while mapped, and
            // touching a page past the new EOF on Windows is
            // EXCEPTION_IN_PAGE_ERROR — process death, not a Rust error.
            // FILE_SHARE_READ makes the OS refuse writes and truncation for as
            // long as the mapping lives. FILE_SHARE_DELETE is added because the
            // blobs are MSI-owned and versioned: an upgrade, repair or uninstall
            // must be able to replace them while apps with the TIP loaded still
            // map them (read-only sharing alone would turn every such install
            // into files-in-use / reboot). A rename keeps the mapping readable.
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                const FILE_SHARE_READ: u32 = 0x0000_0001;
                const FILE_SHARE_DELETE: u32 = 0x0000_0004;
                opts.share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE);
            }
            let file = opts.open(path).ok()?;
            // Refuse to map an empty blob: an empty mapping has no page to
            // fault in, so any read past EOF is fatal on Windows.
            if file.metadata().ok()?.len() == 0 {
                return None;
            }
            // SAFETY: memory-mapped read of our own immutable blob file. On
            // Windows the FILE_SHARE_READ open above keeps writers and
            // truncation out while the mapping is alive (share_mode is a
            // Windows-only guarantee, and the product ships Windows-only); a
            // concurrent rename/delete is allowed by FILE_SHARE_DELETE and does
            // not invalidate the mapping's pages; a short-but-nonempty blob is
            // validated by fst against the mapping length before any read.
            unsafe { memmap2::Mmap::map(&file) }.ok()
        }
        Some(Self {
            unigram: fst::Map::new(mmap(dir.join("unigram.fst"))?).ok()?,
            bigram: mmap(dir.join("bigram.fst")).and_then(|m| fst::Map::new(m).ok()),
            succ: fst::Set::new(mmap(dir.join("succ.fst"))?).ok()?,
        })
    }
}

impl LanguageModel for FstLm {
    fn unigram(&self, w: &str) -> u32 {
        self.unigram.get(w).unwrap_or(0) as u32
    }

    fn bigram(&self, prev: &str, w: &str) -> u32 {
        let key = format!("{prev}{SEP}{w}");
        match &self.bigram {
            Some(map) => map.get(key.as_bytes()).unwrap_or(0) as u32,
            None => 0, // lite pack: unigram-only rank, prediction unaffected
        }
    }

    fn successors(&self, ctx: &[&str], k: usize) -> Vec<String> {
        let Some(prev) = ctx.last() else {
            return Vec::new();
        };
        if prev.is_empty() || k == 0 {
            return Vec::new();
        }
        let prefix = format!("{prev}{SEP}");
        let mut out = Vec::new();
        let mut stream = self.succ.range().ge(prefix.as_bytes()).into_stream();
        while let Some(key) = stream.next() {
            if !key.starts_with(prefix.as_bytes()) {
                break;
            }
            // Key layout: prev \x1F count_desc(8 BE bytes) \x1F cand
            let Some(cand) = key.get(prefix.len() + 8 + 1..) else {
                continue;
            };
            if let Ok(s) = std::str::from_utf8(cand) {
                out.push(s.to_string());
            }
            if out.len() == k {
                break;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fst::{MapBuilder, SetBuilder};
    use std::sync::atomic::{AtomicU64, Ordering};

    static DIR_SEQ: AtomicU64 = AtomicU64::new(0);

    /// Build the three blobs in a temp dir from the same (word, count) /
    /// (prev, cand, count) tables `tools/build_lm` would emit. Successor
    /// keys carry the descending-count encoding documented above.
    fn write_blobs(
        dir: &Path,
        uni: &[(&str, u64)],
        bi: &[(&str, &str, u64)],
        succ: &[(String, String, u64)],
    ) {
        std::fs::create_dir_all(dir).unwrap();
        let mut ub = MapBuilder::memory();
        let mut ukeys: Vec<(&str, u64)> = uni.to_vec();
        ukeys.sort();
        for (w, c) in &ukeys {
            ub.insert(*w, *c).unwrap();
        }
        std::fs::write(dir.join("unigram.fst"), ub.into_inner().unwrap()).unwrap();

        let mut bb = MapBuilder::memory();
        let mut bkeys: Vec<(String, u64)> = bi
            .iter()
            .map(|(p, c, n)| (format!("{p}{SEP}{c}"), *n))
            .collect();
        bkeys.sort();
        for (k, c) in &bkeys {
            bb.insert(k.as_str(), *c).unwrap();
        }
        std::fs::write(dir.join("bigram.fst"), bb.into_inner().unwrap()).unwrap();

        let mut sb = SetBuilder::memory();
        let mut skeys: Vec<Vec<u8>> = succ
            .iter()
            .map(|(p, c, n)| {
                let mut k = Vec::new();
                k.extend_from_slice(p.as_bytes());
                k.push(0x1F);
                k.extend_from_slice(&(u64::MAX - n).to_be_bytes());
                k.push(0x1F);
                k.extend_from_slice(c.as_bytes());
                k
            })
            .collect();
        skeys.sort();
        for k in &skeys {
            sb.insert(k.as_slice()).unwrap();
        }
        std::fs::write(dir.join("succ.fst"), sb.into_inner().unwrap()).unwrap();
    }

    #[test]
    fn fst_lm_reads_the_three_blobs() {
        let dir = std::env::temp_dir().join(format!(
            "avro-lm-test-{}",
            DIR_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        // ami=120, valo=90 (corr), achi=60; bigrams ami→valo=40, valo→achi=30.
        // Successor keys: ami's top = valo (40), achi's none.
        write_blobs(
            &dir,
            &[("ভালো", 90), ("আমি", 120), ("আছি", 60)],
            &[("আমি", "ভালো", 40), ("ভালো", "আছি", 30)],
            &[("আমি".into(), "ভালো".into(), 40)],
        );
        let lm = FstLm::open(&dir).unwrap();
        assert_eq!(lm.unigram("আমি"), 120);
        assert_eq!(lm.unigram("নেই"), 0);
        assert_eq!(lm.bigram("আমি", "ভালো"), 40);
        assert_eq!(lm.bigram("ভালো", "আমি"), 0);
        assert_eq!(lm.successors(&["আমি"], 3), vec!["ভালো".to_string()]);
        assert!(lm.successors(&["আছি"], 3).is_empty());
        assert!(lm.successors(&[], 3).is_empty());
        assert!(lm.successors(&["আমি"], 0).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn no_lm_is_inert() {
        let lm = NoLm;
        assert_eq!(lm.unigram("আমি"), 0);
        assert_eq!(lm.bigram("আমি", "ভালো"), 0);
        assert!(lm.successors(&["আমি"], 3).is_empty());
    }

    #[test]
    fn lite_pack_opens_without_bigram() {
        // The lite LM pack ships unigram+succ only; a missing bigram.fst must
        // degrade the context term to zero, not fail the whole model.
        let dir = std::env::temp_dir().join(format!(
            "avro-lm-lite-{}",
            DIR_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        write_blobs(
            &dir,
            &[("ভালো", 90), ("আমি", 120)],
            &[("আমি", "ভালো", 40)],
            &[("আমি".into(), "ভালো".into(), 40)],
        );
        std::fs::remove_file(dir.join("bigram.fst")).unwrap();
        let lm = FstLm::open(&dir).expect("lite pack must open");
        assert_eq!(lm.unigram("ভালো"), 90);
        assert_eq!(lm.bigram("আমি", "ভালো"), 0); // degraded, not loaded
        assert_eq!(lm.successors(&["আমি"], 3), vec!["ভালো".to_string()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The pack lives in user-writable %APPDATA%; a writer truncating a
    /// mapped blob turns the next touched page into EXCEPTION_IN_PAGE_ERROR
    /// (process death). Opening with FILE_SHARE_READ makes the OS refuse
    /// writes/truncation while the mapping is alive, and FILE_SHARE_DELETE
    /// still lets an installer replace (rename) the blob under it.
    #[cfg(windows)]
    #[test]
    fn mapped_blobs_cannot_be_truncated_but_can_be_replaced() {
        let dir = std::env::temp_dir().join(format!(
            "avro-lm-lock-{}",
            DIR_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        write_blobs(
            &dir,
            &[("আমি", 120)],
            &[],
            &[("আমি".into(), "ভালো".into(), 40)],
        );
        let lm = FstLm::open(&dir).unwrap();
        let err = std::fs::OpenOptions::new()
            .write(true)
            .open(dir.join("unigram.fst"))
            .expect_err("a mapped blob must not be writable");
        assert_eq!(
            err.raw_os_error(),
            Some(32),
            "expected ERROR_SHARING_VIOLATION, got {err:?}"
        );
        // The MSI replaces a versioned blob by rename while hosts map it.
        let moved = dir.join("unigram.fst.moved");
        std::fs::rename(dir.join("unigram.fst"), &moved)
            .expect("a mapped blob must be replaceable (FILE_SHARE_DELETE)");
        // The mapping survives the rename and still serves the same data.
        assert_eq!(lm.unigram("আমি"), 120);
        drop(lm);
        // Released mapping: writing is allowed again.
        std::fs::OpenOptions::new()
            .write(true)
            .open(&moved)
            .expect("mapping dropped");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A zero-length blob must be refused, not mapped: an empty mapping has
    /// no page to fault in and any read past EOF would kill the process.
    #[cfg(windows)]
    #[test]
    fn empty_blob_is_refused() {
        let dir = std::env::temp_dir().join(format!(
            "avro-lm-empty-{}",
            DIR_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("unigram.fst"), b"").unwrap();
        std::fs::write(dir.join("succ.fst"), b"").unwrap();
        assert!(FstLm::open(&dir).is_none(), "empty blob must not map");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn open_missing_dir_is_none() {
        let dir = std::env::temp_dir().join(format!(
            "avro-lm-absent-{}",
            DIR_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        assert!(FstLm::open(&dir).is_none());
    }
}

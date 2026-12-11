//! Offline n-gram table builder (P0 decision: mmap-backed n-gram blobs).
//! Emits `unigram.fst`, `bigram.fst`, `succ.fst` for `crates/parser/src/lm.rs::FstLm`.
//! Tokenization mirrors the engine (Bengali-block + ZWJ/ZWNJ tokens,
//! `canonicalize_bengali` — never NFC; lines are context boundaries). Vocab:
//! every Database.db3 word (MPL-2.0) at count 0 + corpus words with count ≥ 50.
//!
//! Usage:
//! ```text
//! build_lm --out <dir> [--db <Database.db3>] <corpus.txt> [corpus2.txt ...]
//! build_lm --lm <dir> [--k N] <word> [more words...]   # query mode
//! build_lm --checksum <dir>                            # sha256sum manifest
//! ```

use std::collections::{HashMap, HashSet};
use std::io::BufRead;
use std::path::{Path, PathBuf};

use avro_keyboard_parser::bangla::canonicalize_bengali;
use avro_keyboard_parser::database::WordDb;
use avro_keyboard_parser::phonetic_search::BUCKETS;
use fst::{MapBuilder, SetBuilder};

const SEP: char = '\u{1F}';
const MIN_UNIGRAM: u64 = 50;
const MIN_BIGRAM: u64 = 3;
const TOP_SUCCESSORS: usize = 8;

fn is_word_char(c: char) -> bool {
    ('\u{0980}'..='\u{09FF}').contains(&c) || c == '\u{200C}' || c == '\u{200D}'
}

/// Mirror of the eval-harness tokenizer (crates/parser/tests/lm_eval.rs) —
/// keep the two in sync.
fn tokens(line: &str) -> Vec<String> {
    line.split(|c: char| !is_word_char(c))
        .filter(|t| !t.is_empty())
        .map(canonicalize_bengali)
        .filter(|t| !t.is_empty())
        .collect()
}

pub struct BuildStats {
    pub lines: usize,
    pub vocab: usize,
    pub bigrams: usize,
    pub succ_keys: usize,
}

/// `(unigrams, bigrams, line count)`.
type Counts = (HashMap<String, u64>, HashMap<(String, String), u64>, usize);

fn count(corpus: &[PathBuf]) -> Result<Counts, Box<dyn std::error::Error>> {
    let mut uni: HashMap<String, u64> = HashMap::new();
    let mut bi: HashMap<(String, String), u64> = HashMap::new();
    let mut lines = 0usize;
    for path in corpus {
        // Streamed: corpora run to ~1GB here, and read_to_string would hold
        // the whole file in memory alongside the count maps.
        let file = std::fs::File::open(path)?;
        for line in std::io::BufReader::new(file).lines() {
            let line = line?;
            lines += 1;
            let ts = tokens(&line);
            for t in &ts {
                *uni.entry(t.clone()).or_insert(0) += 1;
            }
            for pair in ts.windows(2) {
                *bi.entry((pair[0].clone(), pair[1].clone())).or_insert(0) += 1;
            }
        }
    }
    Ok((uni, bi, lines))
}

fn db_words(db: &Path) -> HashSet<String> {
    let mut out = HashSet::new();
    if let Some(wdb) = WordDb::open(db) {
        for (name, _) in BUCKETS {
            for w in wdb.words(name) {
                out.insert(w);
            }
        }
    }
    out
}

pub fn build(
    corpus: &[PathBuf],
    db: Option<&PathBuf>,
    out: &PathBuf,
) -> Result<BuildStats, Box<dyn std::error::Error>> {
    std::fs::create_dir_all(out)?;
    let (uni, bi, lines) = count(corpus)?;

    let mut vocab: HashSet<String> = db.map_or_else(HashSet::new, |p| db_words(p.as_path()));
    vocab.extend(
        uni.iter()
            .filter(|(_, &c)| c >= MIN_UNIGRAM)
            .map(|(w, _)| w.clone()),
    );

    let kept: Vec<(&String, &String, &u64)> = bi
        .iter()
        .filter(|((p, c), &n)| n >= MIN_BIGRAM && vocab.contains(p) && vocab.contains(c))
        .map(|((p, c), n)| (p, c, n))
        .collect();

    // unigram.fst — vocab membership (db words at count 0) + corpus counts.
    let mut ub = MapBuilder::memory();
    let mut ukeys: Vec<&String> = vocab.iter().collect();
    ukeys.sort();
    for w in &ukeys {
        ub.insert(w.as_str(), uni.get(*w).copied().unwrap_or(0))?;
    }
    std::fs::write(out.join("unigram.fst"), ub.into_inner()?)?;

    // bigram.fst — "prev\x1Fcand" → count.
    let mut bb = MapBuilder::memory();
    let mut bkeys: Vec<(String, u64)> = kept
        .iter()
        .map(|(p, c, n)| (format!("{p}{SEP}{c}"), **n))
        .collect();
    bkeys.sort();
    for (k, n) in &bkeys {
        bb.insert(k.as_str(), *n)?;
    }
    std::fs::write(out.join("bigram.fst"), bb.into_inner()?)?;

    // succ.fst — per prev, top-8 successors by count; the descending-count
    // byte encoding turns a prefix range scan into an ordered top-k read.
    let mut by_prev: HashMap<&String, Vec<(&String, u64)>> = HashMap::new();
    for (p, c, n) in &kept {
        by_prev.entry(p).or_default().push((c, **n));
    }
    let mut skeys: Vec<Vec<u8>> = Vec::new();
    for (prev, cands) in &mut by_prev {
        cands.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        for (c, n) in cands.iter().take(TOP_SUCCESSORS) {
            // prev \x1F + BE(u64::MAX - count) + \x1F + cand — the fixed-width
            // byte encoding FstLm::successors decodes ({:} on the number
            // would emit a VARIABLE-length decimal and shift every decode).
            let mut k = Vec::new();
            k.extend_from_slice(prev.as_bytes());
            k.push(0x1F);
            k.extend_from_slice(&(u64::MAX - n).to_be_bytes());
            k.push(0x1F);
            k.extend_from_slice(c.as_bytes());
            skeys.push(k);
        }
    }
    skeys.sort();
    let mut sb = SetBuilder::memory();
    for k in &skeys {
        sb.insert(k.as_slice())?;
    }
    std::fs::write(out.join("succ.fst"), sb.into_inner()?)?;

    Ok(BuildStats {
        lines,
        vocab: vocab.len(),
        bigrams: kept.len(),
        succ_keys: skeys.len(),
    })
}

fn main() {
    pack_main();
}

/// The distributable LM pack: the blob set + one `manifest.txt`.
///
/// ```text
/// avro-lm-pack 1
/// variant=full|lite
/// created_epoch=<secs-since-epoch>
/// blob <sha256hex> <size> unigram.fst
/// ...
/// ```
///
/// `variant=full` = unigram+bigram+succ (SmartRank with context); `lite` =
/// unigram+succ (8.9 MB raw / 3.6 MB zipped vs 41 MB / 19.2 MB). Two
/// consumers: `verify_pack` (full sha256) and the DLL's cheap load-time
/// check (`crates/tsf/src/settings.rs` — manifest parse + sizes only).
const PACK_BLOBS_FULL: [&str; 3] = ["unigram.fst", "bigram.fst", "succ.fst"];
const PACK_BLOBS_LITE: [&str; 2] = ["unigram.fst", "succ.fst"];

fn pack_blobs(variant: &str) -> &'static [&'static str] {
    if variant == "lite" {
        &PACK_BLOBS_LITE
    } else {
        &PACK_BLOBS_FULL
    }
}

fn write_pack(src: &Path, dest: &Path, variant: &str) -> std::io::Result<()> {
    use sha2::{Digest, Sha256};
    std::fs::create_dir_all(dest)?;
    // created_epoch is secs-since-epoch (no chrono dep); checksums are the
    // real identity.
    let epoch = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut manifest = format!("avro-lm-pack 1\nvariant={variant}\ncreated_epoch={epoch}\n");
    for name in pack_blobs(variant) {
        let bytes = std::fs::read(src.join(name))?;
        let hex = format!("{:02x}", Sha256::digest(&bytes));
        manifest.push_str(&format!("blob {} {} {name}\n", hex, bytes.len()));
        std::fs::write(dest.join(name), &bytes)?;
    }
    // CC-BY-4.0 attribution MUST travel with any distributed pack (the
    // counts derive from the TituLM corpus) — mirrors data/README.md.
    std::fs::write(
        dest.join("ATTRIBUTION.txt"),
        "Avro Keyboard LM pack — n-gram blobs for the SmartRank/prediction features.\n\
         Vocabulary: every word of the Avro Keyboard database (Database.db3), MPL-2.0\n\
         (upstream: OmicronLab/Avro-Keyboard). Word-frequency and word-pair counts\n\
         derived from hishab/titulm-bangla-corpus (Hishab), CC-BY-4.0 —\n\
         https://huggingface.co/datasets/hishab/titulm-bangla-corpus — with\n\
         modifications (pruned per tools/build_lm; Bengali canonicalization per\n\
         github.com/potasiyam/avro-for-windows). License:\n\
         https://creativecommons.org/licenses/by/4.0/\n",
    )?;
    std::fs::write(dest.join("manifest.txt"), manifest)
}

/// Full integrity check: parse `manifest.txt`, then per blob require
/// existence + size + sha256 match. Returns the variant on success.
fn verify_pack(dir: &Path) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    let manifest = std::fs::read_to_string(dir.join("manifest.txt")).map_err(|e| {
        format!(
            "manifest unreadable at {}: {e}",
            dir.join("manifest.txt").display()
        )
    })?;
    let mut variant = String::new();
    let mut blobs = 0usize;
    for line in manifest.lines() {
        if let Some(v) = line.strip_prefix("variant=") {
            variant = v.to_string();
            continue;
        }
        let Some(rest) = line.strip_prefix("blob ") else {
            continue;
        };
        let mut parts = rest.split_ascii_whitespace();
        let (Some(hex), Some(size), Some(name)) = (parts.next(), parts.next(), parts.next()) else {
            return Err(format!("malformed blob line: {line:?}"));
        };
        let path = dir.join(name);
        let bytes = std::fs::read(&path)
            .map_err(|e| format!("blob unreadable: {}: {e}", path.display()))?;
        if bytes.len().to_string() != size {
            return Err(format!(
                "size mismatch for {name}: manifest {size}, disk {}",
                bytes.len()
            ));
        }
        if format!("{:02x}", Sha256::digest(&bytes)) != hex {
            return Err(format!("sha256 mismatch for {name}"));
        }
        blobs += 1;
    }
    if blobs == 0 {
        return Err("manifest carries no blob lines".into());
    }
    if variant != "full" && variant != "lite" {
        return Err(format!("unknown variant {variant:?}"));
    }
    Ok(variant)
}

fn pack_main() {
    let mut args = std::env::args().skip(1);
    let mut out: Option<PathBuf> = None;
    let mut db: Option<PathBuf> = None;
    let mut lm: Option<PathBuf> = None;
    let mut checksum: Option<PathBuf> = None;
    let mut pack: Option<PathBuf> = None;
    let mut verify: Option<PathBuf> = None;
    let mut variant = String::from("full");
    let mut k = 5usize;
    let mut rest: Vec<String> = Vec::new();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--out" => out = args.next().map(PathBuf::from),
            "--db" => db = args.next().map(PathBuf::from),
            // Query mode: load blobs and print successors/unigram for words.
            "--lm" => lm = args.next().map(PathBuf::from),
            // Checksum mode: print a sha256sum-format manifest of the three
            // blobs; redirect stdout to CHECKSUMS.txt for `sha256sum -c`.
            "--checksum" => checksum = args.next().map(PathBuf::from),
            // Pack mode: assemble the distributable pack (--variant
            // full|lite, [--lm SRC] default data/lm) — blobs + manifest.txt
            // with per-blob sha256 + size — then verify what was written.
            // `--verify DIR` re-verifies any pack; the DLL's load-time check
            // is the CHEAP half (sizes only, no hashing).
            "--pack" => pack = args.next().map(PathBuf::from),
            "--verify" => verify = args.next().map(PathBuf::from),
            "--variant" => variant = args.next().unwrap_or_default(),
            "--query" => {} // positional words follow; flag exists for readability
            "--k" => k = args.next().and_then(|v| v.parse().ok()).unwrap_or(5),
            _ => rest.push(a),
        }
    }
    if let Some(dir) = verify {
        match verify_pack(&dir) {
            Ok(v) => println!("PASS: {} LM pack at {}", v, dir.display()),
            Err(e) => {
                eprintln!("FAIL: {e}");
                std::process::exit(1);
            }
        }
        return;
    }
    if let Some(dest) = pack {
        let src = lm.unwrap_or_else(|| PathBuf::from("data/lm"));
        if variant != "full" && variant != "lite" {
            eprintln!("--variant must be full or lite (got {variant})");
            std::process::exit(2);
        }
        write_pack(&src, &dest, &variant).unwrap_or_else(|e| {
            eprintln!("pack failed: {e}");
            std::process::exit(1);
        });
        match verify_pack(&dest) {
            Ok(v) => println!("pack written + verified: {v} pack at {}", dest.display()),
            Err(e) => {
                eprintln!("pack verify FAILED after write: {e}");
                std::process::exit(1);
            }
        }
        return;
    }
    if let Some(dir) = checksum {
        use sha2::{Digest, Sha256};
        let mut failed = false;
        for name in ["unigram.fst", "bigram.fst", "succ.fst"] {
            let p = dir.join(name);
            match std::fs::read(&p) {
                Ok(bytes) => {
                    println!("{:02x}  {name}", Sha256::digest(&bytes));
                }
                Err(e) => {
                    eprintln!("read failed: {}: {e}", p.display());
                    failed = true;
                }
            }
        }
        std::process::exit(if failed { 1 } else { 0 });
    }
    if let Some(dir) = lm {
        use avro_keyboard_parser::LanguageModel;
        let model = avro_keyboard_parser::FstLm::open(&dir)
            .unwrap_or_else(|| panic!("no LM blobs under {}", dir.display()));
        if rest.is_empty() {
            eprintln!("query mode: build_lm --lm <dir> [--k N] <word> [more words...]");
            std::process::exit(2);
        }
        let ctx: Vec<&str> = rest.iter().map(|s| s.as_str()).collect();
        println!(
            "unigram({}) = {}",
            ctx.last().unwrap(),
            model.unigram(ctx.last().unwrap())
        );
        println!(
            "successors({ctx:?}) top-{k}: {:?}",
            model.successors(&ctx, k)
        );
        return;
    }
    let Some(out) = out else {
        eprintln!("usage: build_lm --out <dir> [--db <Database.db3>] <corpus.txt>...");
        std::process::exit(2);
    };
    if rest.is_empty() {
        eprintln!("usage: build_lm --out <dir> [--db <Database.db3>] <corpus.txt>...");
        std::process::exit(2);
    }
    let corpora: Vec<PathBuf> = rest.iter().map(PathBuf::from).collect();
    match build(&corpora, db.as_ref(), &out) {
        Ok(s) => println!(
            "lines={} vocab={} bigrams={} succ_keys={} -> {}",
            s.lines,
            s.vocab,
            s.bigrams,
            s.succ_keys,
            out.display()
        ),
        Err(e) => {
            eprintln!("build failed: {e}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use avro_keyboard_parser::LanguageModel;

    #[test]
    fn builds_blobs_from_tiny_corpus_and_round_trips() {
        let dir = std::env::temp_dir().join(format!("avro-buildlm-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // 60 identical lines: আমি ভালো আছি — unigrams 60 (≥ MIN_UNIGRAM),
        // bigrams 59 (≥ MIN_BIGRAM); আছি ends every line → no successors.
        let mut text = String::new();
        for _ in 0..60 {
            text.push_str("আমি ভালো আছি\n");
        }
        let corpus = dir.join("corpus.txt");
        std::fs::write(&corpus, text).unwrap();

        let stats = build(&[corpus], None, &dir).unwrap();
        assert_eq!(stats.lines, 60);
        assert_eq!(stats.vocab, 3);
        assert_eq!(stats.bigrams, 2);

        let lm = avro_keyboard_parser::FstLm::open(&dir).unwrap();
        assert_eq!(lm.unigram("আমি"), 60);
        assert_eq!(lm.bigram("আমি", "ভালো"), 60); // once per line × 60
        assert_eq!(lm.successors(&["আমি"], 3), vec!["ভালো".to_string()]);
        assert!(lm.successors(&["আছি"], 3).is_empty());
        // Rare corpus words (count < 50) cannot enter the vocab.
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bigrams_never_cross_lines() {
        let dir = std::env::temp_dir().join(format!("avro-buildlm-x-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let corpus = dir.join("corpus.txt");
        // Same two words on consecutive LINES — no bigram between them.
        std::fs::write(&corpus, "আমি\nভালো\n".repeat(60)).unwrap();
        let stats = build(&[corpus], None, &dir).unwrap();
        assert_eq!(stats.bigrams, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Pack fixture: a src dir with the three blob NAMES (content irrelevant
    /// to the pack layer) — exercises write_pack/verify_pack end to end.
    fn pack_src(tag: &str) -> (PathBuf, PathBuf) {
        let base = std::env::temp_dir().join(format!("avro-pack-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let src = base.join("src");
        std::fs::create_dir_all(&src).unwrap();
        for (name, body) in [
            ("unigram.fst", "u".repeat(64)),
            ("bigram.fst", "b".repeat(32)),
            ("succ.fst", "s".repeat(48)),
        ] {
            std::fs::write(src.join(name), body).unwrap();
        }
        (src, base.join("pack"))
    }

    #[test]
    fn pack_full_and_lite_roundtrip() {
        for (variant, expect_blobs) in [("full", 3), ("lite", 2)] {
            let (src, dest) = pack_src(&format!("{variant}-{}", line!()));
            write_pack(&src, &dest, variant).unwrap();
            let got = verify_pack(&dest).unwrap();
            assert_eq!(got, variant);
            let manifest = std::fs::read_to_string(dest.join("manifest.txt")).unwrap();
            assert!(manifest.starts_with("avro-lm-pack 1\n"));
            assert_eq!(
                manifest.lines().filter(|l| l.starts_with("blob ")).count(),
                expect_blobs
            );
            let _ = std::fs::remove_dir_all(dest.parent().unwrap());
        }
    }

    #[test]
    fn pack_verify_rejects_tampering() {
        // Size tamper (append a byte): the cheap check the DLL runs.
        let (src, dest) = pack_src("tamper-size");
        write_pack(&src, &dest, "lite").unwrap();
        let p = dest.join("unigram.fst");
        let mut bytes = std::fs::read(&p).unwrap();
        bytes.push(b'x');
        std::fs::write(&p, &bytes).unwrap();
        assert!(verify_pack(&dest).is_err());
        let _ = std::fs::remove_dir_all(dest.parent().unwrap());

        // Content tamper (same size, different byte): only sha256 catches.
        let (src, dest) = pack_src("tamper-hash");
        write_pack(&src, &dest, "lite").unwrap();
        let p = dest.join("succ.fst");
        let mut bytes = std::fs::read(&p).unwrap();
        bytes[0] = b'!';
        std::fs::write(&p, &bytes).unwrap();
        assert!(verify_pack(&dest).is_err());
        let _ = std::fs::remove_dir_all(dest.parent().unwrap());

        // Missing manifest.
        let (src, dest) = pack_src("no-manifest");
        write_pack(&src, &dest, "lite").unwrap();
        std::fs::remove_file(dest.join("manifest.txt")).unwrap();
        assert!(verify_pack(&dest).is_err());
        let _ = std::fs::remove_dir_all(dest.parent().unwrap());
    }
}

//! parser-capi — C ABI over the phonetic engine for the C# WinUI prototype:
//! `avro_parse` (JSON in/out) + `avro_free`, with a thread-local engine
//! cache rebuilt only when the options blob drifts. Explicit `db_path`/
//! `dict_path` win; otherwise walk up from the host exe for `data\<file>`.

use std::cell::RefCell;
use std::ffi::{c_char, CStr, CString};
use std::path::PathBuf;

use avro_keyboard_parser::{Autocorrect, Engine, EngineOptions, PhoneticMode, WordDb};

#[derive(serde::Deserialize, Default)]
#[serde(default)]
struct Request {
    input: String,
    mode: String,
    autocorrect: bool,
    jo_nukta: bool,
    pipe_to_dot: bool,
    save_candidate: bool,
    smart_rank: bool,
    predict: bool,
    word_completion: bool,
    db_path: String,
    dict_path: String,
    lm_dir: String,
    candidate_path: String,
}

fn options_of(req: &Request) -> EngineOptions {
    // Canonical parser (issue #104); a miss keeps this ABI's previous
    // default (Char), matching the pre-dedup behavior of this call site.
    let mode = req.mode.parse().unwrap_or(PhoneticMode::Char);
    EngineOptions {
        enable_jo_nukta: req.jo_nukta,
        pipe_to_dot: req.pipe_to_dot,
        autocorrect: req.autocorrect,
        phonetic_mode: mode,
        save_candidate: req.save_candidate,
        smart_rank: req.smart_rank,
        predict: req.predict,
        word_completion: req.word_completion,
        ..EngineOptions::default()
    }
}

fn find_data(file: &str, override_path: &str) -> Option<PathBuf> {
    let p = PathBuf::from(override_path);
    if p.is_file() {
        return Some(p);
    }
    let mut dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    for _ in 0..10 {
        let candidate = dir.join("data").join(file);
        if candidate.is_file() {
            return Some(candidate);
        }
        if !dir.pop() {
            break;
        }
    }
    None
}

fn find_data_dir(name: &str, override_path: &str) -> Option<PathBuf> {
    let p = PathBuf::from(override_path);
    if p.is_dir() {
        return Some(p);
    }
    let mut dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    for _ in 0..10 {
        let candidate = dir.join("data").join(name);
        if candidate.is_dir() {
            return Some(candidate);
        }
        if !dir.pop() {
            break;
        }
    }
    None
}

fn candidate_options_path(override_path: &str) -> Option<PathBuf> {
    let p = PathBuf::from(override_path);
    if p.is_file() {
        return Some(p);
    }
    let p = PathBuf::from(std::env::var("APPDATA").ok()?)
        .join("AvroKeyboard")
        .join("CandidateOptions.dat");
    p.is_file().then_some(p)
}

struct Cached {
    key: String,
    engine: Engine,
    db_attached: bool,
}

thread_local! {
    static CACHED: RefCell<Option<Cached>> = const { RefCell::new(None) };
}

fn parse(req: &Request) -> String {
    let key = format!(
        "{mode}|{ac}|{jn}|{pd}|{sc}|{sr}|{pr}|{wc}|{db}|{dict}|{lm}|{cand}",
        mode = req.mode,
        ac = req.autocorrect,
        jn = req.jo_nukta,
        pd = req.pipe_to_dot,
        sc = req.save_candidate,
        sr = req.smart_rank,
        pr = req.predict,
        wc = req.word_completion,
        db = req.db_path,
        dict = req.dict_path,
        lm = req.lm_dir,
        cand = req.candidate_path,
    );
    CACHED.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.as_ref().map(|c| c.key != key).unwrap_or(true) {
            let mut engine = Engine::new(options_of(req));
            let db_attached = find_data("Database.db3", &req.db_path)
                .and_then(|p| WordDb::open(&p))
                .map(|db| {
                    engine.attach_db(db);
                    true
                })
                .unwrap_or(false);
            if let Some(dict) = find_data("autodict.dct", &req.dict_path) {
                engine.with_autocorrect(Autocorrect::load(&dict));
            }
            // Mirror the TSF lane's data wiring (service.rs:379-416), scoped to
            // this C API lane: SmartRank LM + remembered candidate choices.
            if let Some(dir) = find_data_dir("lm", &req.lm_dir) {
                if let Some(lm) = avro_keyboard_parser::FstLm::open(&dir) {
                    engine.attach_lm(std::sync::Arc::new(lm));
                }
            }
            if let Some(path) = candidate_options_path(&req.candidate_path) {
                if let Ok(text) = std::fs::read_to_string(&path) {
                    engine.with_candidate_dict(
                        avro_keyboard_parser::candidate_dict::parse_candidate_options(&text),
                    );
                }
            }
            *slot = Some(Cached {
                key,
                engine,
                db_attached,
            });
        }
        // Panic-free C ABI (release gate #66): the slot was set above behind
        // the same exclusive borrow, so this is unreachable in practice — but
        // a C caller must never observe an unwind across the ABI boundary.
        let Some(cached) = slot.as_mut() else {
            return r#"{"error":"engine init failed"}"#.to_string();
        };
        // Drop the per-request reset(): it wiped committed-word history, so
        // bigram context never survived to the next request. commit(None)
        // still clears the English buffer/phonetic cache for a fresh full-word
        // request (the unchanged C ABI contract) while keeping that history —
        // the same distinction the TSF lane makes between commit and reset.
        cached.engine.commit(None);
        let mut out = String::new();
        for ch in req.input.chars() {
            out = cached.engine.translate(ch);
        }
        let candidates: Vec<String> = cached.engine.last_candidates().to_vec();
        serde_json::json!({
            "output": out,
            "candidates": candidates,
            "db": cached.db_attached,
        })
        .to_string()
    })
}

fn into_cstring(s: String) -> *mut c_char {
    match CString::new(s) {
        Ok(c) => c.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

/// Parse `{"input", "mode", ...}` → `{"output", "candidates", "db"}`.
/// The caller owns the returned buffer and releases it with `avro_free`.
///
/// # Safety
/// `json` must be null or a valid NUL-terminated C string.
#[no_mangle]
pub unsafe extern "C" fn avro_parse(json: *const c_char) -> *mut c_char {
    if json.is_null() {
        return std::ptr::null_mut();
    }
    // SAFETY: C ABI contract — the caller passes a valid NUL-terminated pointer per avro_parse's documented contract; null-checked above.
    let req: Request = match unsafe { CStr::from_ptr(json) }
        .to_str()
        .ok()
        .and_then(|s| serde_json::from_str(s).ok())
    {
        Some(r) => r,
        None => return into_cstring(r#"{"error":"bad request"}"#.to_string()),
    };
    into_cstring(parse(&req))
}

/// Free a buffer returned by `avro_parse`.
///
/// # Safety
/// `ptr` must be null or a buffer returned by `avro_parse` (and not freed twice).
#[no_mangle]
pub unsafe extern "C" fn avro_free(ptr: *mut c_char) {
    if !ptr.is_null() {
        // SAFETY: the pointer was produced by into_cstring in this module; the API contract assigns ownership of returned buffers to avro_free (freeing a foreign pointer would be UB and is out of contract).
        unsafe { drop(CString::from_raw(ptr)) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::path::Path;
    use std::sync::atomic::{AtomicU64, Ordering};

    use avro_keyboard_parser::candidate_dict::render_candidate_options;
    use fst::{MapBuilder, SetBuilder};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    fn temp(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!(
            "avro-capi-{tag}-{}",
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&p);
        p
    }

    fn write_tiny_lm(dir: &Path) {
        std::fs::create_dir_all(dir).unwrap();
        let sep = '\u{1f}';

        let mut ub = MapBuilder::memory();
        ub.insert("আমি", 10).unwrap();
        std::fs::write(dir.join("unigram.fst"), ub.into_inner().unwrap()).unwrap();

        let mut bb = MapBuilder::memory();
        bb.insert(format!("আমি{sep}ভালো"), 5).unwrap();
        std::fs::write(dir.join("bigram.fst"), bb.into_inner().unwrap()).unwrap();

        let mut sb = SetBuilder::memory();
        let mut key = Vec::new();
        key.extend_from_slice("আমি".as_bytes());
        key.push(0x1f);
        key.extend_from_slice(&(u64::MAX - 5).to_be_bytes());
        key.push(0x1f);
        key.extend_from_slice("ভালো".as_bytes());
        sb.insert(&key).unwrap();
        std::fs::write(dir.join("succ.fst"), sb.into_inner().unwrap()).unwrap();
    }

    #[test]
    fn capi_wires_lm_and_candidate_dict_and_keeps_bigram_context() {
        let lm_dir = temp("lm");
        write_tiny_lm(&lm_dir);
        let cand_dir = temp("cand");
        std::fs::create_dir_all(&cand_dir).unwrap();
        let cand_path = cand_dir.join("CandidateOptions.dat");
        let saved = "আমার";
        let mut map = HashMap::new();
        map.insert("ami".to_string(), saved.to_string());
        std::fs::write(&cand_path, render_candidate_options(&map)).unwrap();

        let req = Request {
            input: "ami".into(),
            mode: "Dict".into(),
            save_candidate: true,
            smart_rank: true,
            predict: true,
            db_path: cand_path.to_string_lossy().into_owned(),
            lm_dir: lm_dir.to_string_lossy().into_owned(),
            candidate_path: cand_path.to_string_lossy().into_owned(),
            ..Default::default()
        };

        let json = parse(&req);
        assert!(json.contains("\"output\""), "parse must succeed: {json}");

        CACHED.with(|cell| {
            let mut slot = cell.borrow_mut();
            let cached = slot.as_mut().expect("cached engine must exist after parse");

            assert_eq!(
                cached
                    .engine
                    .candidate_dict()
                    .get("ami")
                    .map(String::as_str),
                Some(saved),
                "candidate dict must be attached in the C API lane"
            );

            cached.engine.commit(Some("আমি"));
            assert_eq!(
                cached.engine.predict_next(3),
                vec!["ভালো".to_string()],
                "LM must be attached in the C API lane"
            );
        });

        // A second request with the SAME key must not wipe the committed
        // context — the per-request reset() was the thing killing bigrams.
        let _ = parse(&req);
        CACHED.with(|cell| {
            let slot = cell.borrow();
            let cached = slot.as_ref().expect("cached engine");
            assert_eq!(
                cached.engine.history().back().map(String::as_str),
                Some("আমি"),
                "per-request reset() must not clear bigram history"
            );
        });
    }
}

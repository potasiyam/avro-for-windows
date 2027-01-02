//! Keystroke-level engine, ported from Avro-Keyboard's `clsE2BCharBased.pas`
//! (MPL-2.0): owns the English buffer (`EnglishT`), reparses on every key, and
//! ports the Tier-0 `ParseAndSend` candidate pipeline (clsE2BCharBased.pas
//! :1143-1292). Without the candidate window the committed text is always the
//! default-selected candidate.

use std::collections::HashMap;

use crate::autocorrect::Autocorrect;
use crate::bangla::{
    is_kar, is_vowel, B_0, B_1, B_2, B_3, B_4, B_5, B_6, B_7, B_8, B_9, B_AA, B_AAKAR, B_ANUSHAR,
    B_B, B_BH, B_C, B_DD, B_E, B_EKAR, B_HASANTA, B_I, B_IKAR, B_J, B_K, B_KHANDATTA, B_L, B_M,
    B_N, B_NGA, B_O, B_P, B_PH, B_R, B_S, B_T, B_TT, B_U, B_Y,
};
use crate::database::WordDb;
use crate::lm::LanguageModel;
use crate::parser::PhoneticParser;
use crate::phonetic_search::{
    completion_search, fix_zwnj_zwj, fuzzy_and_search, regex_and_search_without_standalone_e,
    similar_sort,
};

/// `Max_EnglishLength` (clsE2BCharBased.pas:27): words longer than this skip
/// the dictionary path.
const MAX_ENGLISH_LENGTH: usize = 50;

/// Hard cap on the phonetic composition buffer (`EnglishT`), in CHARS. Once
/// the buffer holds this many characters, further keystrokes are ignored: the
/// buffer is left untouched and the current composition is returned.
///
/// Rationale (issue #36): `compose()` reparses the WHOLE buffer on every
/// keystroke (the T1/T2 converts plus the dictionary pipeline), so an
/// unbounded buffer makes per-keystroke work grow quadratically with the
/// composition length, and the WinUI Playground calls the shim synchronously
/// with no debounce — a paste-like burst of characters freezes the UI. The
/// cap bounds both the memory and the per-keystroke work. The dictionary
/// pipeline is skipped for `mid_len > MAX_ENGLISH_LENGTH`, but the cost does
/// not stop there: the T1/T2 converts, `cut_text` and `english.clone()` all
/// still run over the whole buffer.
///
/// This is a deliberate IMPROVEMENT OVER CLASSIC, not a parity change: classic
/// Avro (`clsE2BCharBased.pas`) keeps an unbounded Delphi string in
/// `EnglishT`. 256 is far above the dictionary path's length limit
/// (`MAX_ENGLISH_LENGTH`, 50), so no realistic word is truncated.
pub const MAX_COMPOSITION_CHARS: usize = 256;

/// Prediction rows offered per commit — digits 1-9 select them.
const PREDICTION_COUNT: usize = 9;

/// Whole-preview-list target; completion budget = target minus the
/// classic rows already present, so long exact lists get no completions.
const COMPLETION_LIST_TARGET: usize = 9;
const COMPLETION_MAX_ROWS: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhoneticMode {
    /// Word-dictionary lookup first.
    Dict,
    /// Character-based decomposition (Avro's registry default,
    /// uRegistrySettings.pas:164/:323).
    Char,
    /// Character-only (no dictionary).
    OnlyChar,
}

impl std::str::FromStr for PhoneticMode {
    type Err = ();

    /// Canonical string parse (issue #104): trims whitespace, then matches
    /// `DICT`/`CHAR`/`ONLYCHAR` case-insensitively. Every reader of the
    /// `PhoneticMode` setting routes through this so the three former
    /// hand-rolled parsers cannot drift again; callers map the miss to
    /// their own default.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_uppercase().as_str() {
            "DICT" => Ok(PhoneticMode::Dict),
            "CHAR" => Ok(PhoneticMode::Char),
            "ONLYCHAR" => Ok(PhoneticMode::OnlyChar),
            _ => Err(()),
        }
    }
}

// PartialEq but not Eq: lm_bigram_weight is f32 (SmartRank context weight β).
#[derive(Debug, Clone, PartialEq)]
pub struct EngineOptions {
    /// Auto vowel forming (dead-key). On by default.
    pub vowel_formating: bool,
    /// Legacy movable reph scanning. Off by default.
    pub old_style_reph: bool,
    /// `.` types ্ (hasanta + jo-fola). On by default.
    pub enable_jo_nukta: bool,
    /// `|` types a literal `.` (period) — the escape hatch, since the plain
    /// `.` key gives a dāri. Avro default 'YES' (VK_OEM_5); §engine-quirks.
    pub pipe_to_dot: bool,
    /// Auto-correct hasanta+vowel into reph/chandra forms. On by default.
    pub automatically_fix_chandra: bool,
    /// Numpad produces Bangla digits. Off by default.
    pub numpad_bangla: bool,
    /// Full legacy old-style orthography. Off by default.
    pub full_old_style_typing: bool,
    /// Phonetic mode priority.
    pub phonetic_mode: PhoneticMode,
    /// Apply autocorrect from autodict.dct. On by default.
    pub autocorrect: bool,
    /// Show the candidate/preview window (`ShowPrevWindow`, default 'Yes').
    /// 'NO' routes to the char-only path in classic (:1174-1185).
    pub show_prev_window: bool,
    /// Tab cycles candidates (`TabBrowsing`, default 'YES').
    pub tab_browsing: bool,
    /// Window follows the caret (`FollowCaretByDefault`, default 'Yes').
    pub follow_caret: bool,
    /// Remember manual candidate choices (`SaveCandidate`, default 'YES').
    pub save_candidate: bool,
    /// OUR extension: inject a remembered CandidateDict pick into the preview
    /// list even when the regex search can't produce it (classic's
    /// contains() gate never showed such memories). Default OFF = classic.
    pub restore_saved_candidate: bool,
    /// Next-word prediction: after each commit, offer the LM's top
    /// successors of the committed word. Default OFF; inert without an LM.
    pub predict: bool,
    /// Misspelling reach (`FuzzyMatch`): when the exact dictionary search
    /// finds NOTHING, offer dictionary rows within a bounded Levenshtein
    /// distance of the typed word's Bangla conversion. Default OFF = classic.
    pub fuzzy_match: bool,
    /// Word completion (`WordCompletion`): while a word is mid-composition,
    /// also offer FULL dictionary words extending the prefix, appended after
    /// the exact rows so the default selection stays classic. Default OFF.
    pub word_completion: bool,
    /// SmartRank (OUR option — classic has no such key): reorder DICT
    /// candidates by LM weight (corpus unigram + bigram from the last
    /// committed word). Default OFF = byte-identical classic ordering.
    pub smart_rank: bool,
    /// SmartRank context weight β: multiplier on the bigram term of the
    /// score `ln(uni+1) + β·ln(bi+1)`. 1.0 = the measured baseline (β=2
    /// gained +0.1 pt — not significant; misses are romanization ambiguity).
    pub lm_bigram_weight: f32,
}

impl Default for EngineOptions {
    fn default() -> Self {
        Self {
            vowel_formating: true,
            old_style_reph: false,
            enable_jo_nukta: false,
            pipe_to_dot: true,
            automatically_fix_chandra: true,
            numpad_bangla: false,
            full_old_style_typing: false,
            // Avro registry default 'CHAR'; the shipped product default is
            // DICT (deliberate divergence) — this stays CHAR as the faithful
            // base the test corpus is built on.
            phonetic_mode: PhoneticMode::Char,
            autocorrect: true,
            // uRegistrySettings.pas:162-167 — all four default Yes/YES.
            show_prev_window: true,
            tab_browsing: true,
            follow_caret: true,
            save_candidate: true,
            smart_rank: false,
            lm_bigram_weight: 1.0,
            // OUR extension: re-surface a remembered CandidateDict pick even
            // when the regex search can't produce it. Default false = classic.
            restore_saved_candidate: false,
            predict: false,
            fuzzy_match: false,
            word_completion: false,
        }
    }
}

impl EngineOptions {
    /// The PRODUCT's fresh-install defaults — what a reset must restore.
    /// Folded from [`crate::settings_defaults::SETTINGS_DEFAULTS`] (the single
    /// source shared with the DLL's absent-key loader, config's writer and the
    /// C# `new EngineOptions()`); the config crate's whole-struct parity test
    /// and the parser crate's C# parking test keep them locked together.
    /// NOT the same as `default()` above, which stays the classic-faithful
    /// test base (CHAR mode — the deliberate §product-defaults divergence).
    pub fn product_defaults() -> Self {
        use crate::settings_defaults as sd;
        Self {
            enable_jo_nukta: sd::bool_default(sd::KEY_ENABLE_JO_NUKTA),
            pipe_to_dot: sd::bool_default(sd::KEY_PIPE_TO_DOT),
            autocorrect: sd::bool_default(sd::KEY_PHONETIC_AUTOCORRECT),
            phonetic_mode: sd::phonetic_mode_default(sd::KEY_PHONETIC_MODE),
            old_style_reph: sd::bool_default(sd::KEY_OLD_STYLE_REPH),
            vowel_formating: sd::bool_default(sd::KEY_VOWEL_FORMATING),
            automatically_fix_chandra: sd::bool_default(sd::KEY_AUTOMATICALLY_FIX_CHANDRA),
            numpad_bangla: sd::bool_default(sd::KEY_NUMPAD_BANGLA),
            full_old_style_typing: sd::bool_default(sd::KEY_FULL_OLD_STYLE_TYPING),
            show_prev_window: sd::bool_default(sd::KEY_SHOW_PREV_WINDOW),
            tab_browsing: sd::bool_default(sd::KEY_TAB_BROWSING),
            follow_caret: sd::bool_default(sd::KEY_FOLLOW_CARET),
            save_candidate: sd::bool_default(sd::KEY_SAVE_CANDIDATE),
            // SmartRank / next-word / word completion stay OFF (issue #6);
            // the parked fuzzy-on-miss stays NO too.
            smart_rank: sd::bool_default(sd::KEY_SMART_RANK),
            restore_saved_candidate: sd::bool_default(sd::KEY_RESTORE_SAVED_CANDIDATE),
            predict: sd::bool_default(sd::KEY_PREDICT),
            fuzzy_match: sd::bool_default(sd::KEY_FUZZY_MATCH),
            word_completion: sd::bool_default(sd::KEY_WORD_COMPLETION),
            lm_bigram_weight: 1.0, // SmartRank β — not registry-exposed
        }
    }
}

/// Windows virtual-key codes used by the key gate (subset of `VirtualKeyCode`).
pub mod vk {
    pub const VK_BACK: u32 = 0x08;
    pub const VK_RETURN: u32 = 0x0D;
    pub const VK_ESCAPE: u32 = 0x1B;
    pub const VK_SPACE: u32 = 0x20;
    pub const VK_INSERT: u32 = 0x2D;
    pub const VK_NUMPAD0: u32 = 0x60;
    pub const VK_DECIMAL: u32 = 0x6E;
    pub const VK_DIVIDE: u32 = 0x6F;
    pub const VK_OEM_1: u32 = 0xBA;
    pub const VK_OEM_PLUS: u32 = 0xBB;
    pub const VK_OEM_COMMA: u32 = 0xBC;
    pub const VK_OEM_MINUS: u32 = 0xBD;
    pub const VK_OEM_PERIOD: u32 = 0xBE;
    pub const VK_OEM_2: u32 = 0xBF;
    pub const VK_OEM_3: u32 = 0xC0;
    pub const VK_OEM_4: u32 = 0xDB;
    pub const VK_OEM_5: u32 = 0xDC;
    pub const VK_OEM_6: u32 = 0xDD;
    pub const VK_OEM_7: u32 = 0xDE;
    pub const VK_PACKET: u32 = 0xE7;
}

/// The phonetic engine: an `EnglishT` buffer + the ported parser.
pub struct Engine {
    pub options: EngineOptions,
    parser: PhoneticParser,
    /// `EnglishT` — the pending romanized buffer.
    english: String,
    /// Autocorrect dictionary (`autodict.dct`), the ported `dict` global.
    autocorrect: Autocorrect,
    /// Optional word database for candidate lookup.
    db: Option<WordDb>,
    /// The `Suffix` table (English → Bangla), loaded once on `attach_db`
    /// (`uDBase.LoadSuffix` → the global `Suffix` TDictionary).
    suffix: HashMap<String, String>,
    /// `PhoneticCache` (clsE2BCharBased.pas:31-53): slot *i* remembers the
    /// raw search results for the length-*i* `Middle_Main_T` last searched.
    /// Delphi indexes 1..50; slot 0 is unused.
    phonetic_cache: [Option<(String, Vec<String>)>; MAX_ENGLISH_LENGTH + 1],
    /// The full candidate list from the last parse — what the preview window
    /// (`frmPrevW.List`) would show: `[T1, (T2 if different), dictionary
    /// candidates ≠ T1/T2, raw English]`. For the T5 candidate window.
    last_candidates: Vec<String>,
    /// `CandidateDict` — remembered manual choices (`CandidateOptions.dat`),
    /// consulted FIRST in the selection table (:1234-1237).
    candidate_dict: HashMap<String, String>,
    /// Current selection index into `last_candidates` (`List.ItemIndex`).
    selected_index: Option<usize>,
    /// `ManuallySelectedCandidate` (:1291/:1540/:1558) — set by manual
    /// selection, cleared at the end of the next parse.
    manually_selected: bool,
    /// The last two COMMITTED words — context for SmartRank and next-word
    /// prediction. Inert until an LM feature reads it; `reset()` clears it,
    /// so a word lost to focus loss never pollutes the context.
    history: std::collections::VecDeque<String>,
    /// The language model for SmartRank. `None` (blobs absent) = classic
    /// ordering even with the switch on.
    lm: Option<std::sync::Arc<dyn LanguageModel>>,
    /// `Predicting` window state: after a commit, the candidate list
    /// holds next-word predictions until a pick (chains) or any released
    /// key dismisses it. Pure data — the TSF layer shows it like composition.
    predicting: bool,
}

impl Engine {
    pub fn new(options: EngineOptions) -> Self {
        Self {
            options,
            parser: PhoneticParser::avro(),
            english: String::new(),
            autocorrect: Autocorrect::empty(),
            db: None,
            suffix: HashMap::new(),
            phonetic_cache: std::array::from_fn(|_| None),
            last_candidates: Vec::new(),
            candidate_dict: HashMap::new(),
            selected_index: None,
            manually_selected: false,
            history: std::collections::VecDeque::new(),
            lm: None,
            predicting: false,
        }
    }

    /// Load the autocorrect dictionary (port of `InitDict`/`LoadDict`).
    pub fn with_autocorrect(&mut self, dict: Autocorrect) -> &mut Self {
        self.autocorrect = dict;
        self.parser.with_autocorrect(self.autocorrect.map().clone());
        self
    }

    /// Attach the word database used by the DICT candidate path; also loads
    /// the suffix table (Delphi loads both once per process at startup),
    /// canonicalized through the Bengali closure (§bangla-nfc) so spliced
    /// candidates stay precomposed.
    pub fn attach_db(&mut self, db: WordDb) -> &mut Self {
        self.suffix = db
            .suffix()
            .into_iter()
            .map(|(en, bn)| (en, crate::bangla::canonicalize_bengali(&bn)))
            .collect();
        self.db = Some(db);
        self
    }

    pub fn db(&self) -> Option<&WordDb> {
        self.db.as_ref()
    }

    /// Attach the language model used by SmartRank (cheap: the blobs are
    /// mmap'd). Attaching unconditionally when the files exist makes the
    /// config toggle instant.
    pub fn attach_lm(&mut self, lm: std::sync::Arc<dyn LanguageModel>) -> &mut Self {
        self.lm = Some(lm);
        self
    }

    /// Current pending English buffer (`EnglishT`).
    pub fn buffer(&self) -> &str {
        &self.english
    }

    /// The candidate list from the last parse (preview-window contents).
    pub fn last_candidates(&self) -> &[String] {
        &self.last_candidates
    }

    /// Load remembered manual choices (`CandidateOptions.dat` contents).
    /// Values are canonicalized on the way in — classic may write decomposed
    /// forms, and the selection table's `contains` is byte-equality
    /// (§bangla-nfc); an uncanonicalized entry would be silently ignored.
    pub fn with_candidate_dict(&mut self, map: HashMap<String, String>) -> &mut Self {
        self.candidate_dict = map
            .into_iter()
            .map(|(k, v)| (k, crate::bangla::canonicalize_bengali(&v)))
            .collect();
        self
    }

    /// Current remembered choices (for persisting `CandidateOptions.dat`).
    pub fn candidate_dict(&self) -> &HashMap<String, String> {
        &self.candidate_dict
    }

    /// Index of the current selection in `last_candidates`.
    pub fn selected_index(&self) -> Option<usize> {
        self.selected_index
    }

    /// `Parser.Convert(input)`: deterministic word -> Bangla conversion with
    /// the ENGINE's autocorrect option. The parser's transient flag is
    /// re-synced from the options first: `compose()` leaves it ON or OFF
    /// depending on which T1/T2 path ran last, and this API must not inherit
    /// that residue.
    pub fn convert(&mut self, input: &str) -> String {
        self.parser
            .set_autocorrect_enabled(self.options.autocorrect);
        self.parser.convert(input)
    }

    /// Port of `AddStr` + `ParseAndSend`: append a keystroke character to the
    /// buffer and return the new composed Bangla (the default-selected
    /// candidate). Space/Enter/Tab are handled by the TSF layer (commit + reset).
    ///
    /// #36: the buffer is capped at `MAX_COMPOSITION_CHARS`; a keystroke that
    /// would exceed it is ignored and the current composition is returned.
    pub fn translate(&mut self, ch: char) -> String {
        // PipeToDot (Avro default 'YES'): `|` feeds the parser ".`", which
        // Dot()'s Cnv('.`', '.') collapses to a literal period (plain '.' gives
        // a dāri). §engine-quirks.
        if self.options.pipe_to_dot && ch == '|' {
            return self.translate_seq(".`");
        }
        // #36: cap check BEFORE the push, so the buffer never exceeds the cap.
        if self.english.chars().count() >= MAX_COMPOSITION_CHARS {
            return self.current_composition();
        }
        self.english.push(ch);
        self.compose()
    }

    /// Feed an already key-map-substituted SEQUENCE to the engine — the
    /// mirror of classic `AddStr(Str)` for the keys whose classic route is a
    /// multi-char string: VK_DECIMAL's `` AddStr('.`') `` (audit #118, F-1).
    /// `translate('|')` under PipeToDot routes here with the same ".`".
    ///
    /// #36: the sequence is all-or-nothing. If the WHOLE sequence does not
    /// fit under `MAX_COMPOSITION_CHARS`, nothing is appended and the current
    /// composition is returned without a reparse: a truncated sequence could
    /// change meaning (at 255 chars the PipeToDot ".`" would append only ".",
    /// a dāri, instead of the intended period).
    pub fn translate_seq(&mut self, s: &str) -> String {
        let remaining = MAX_COMPOSITION_CHARS.saturating_sub(self.english.chars().count());
        if s.chars().count() > remaining {
            return self.current_composition();
        }
        self.english.push_str(s);
        self.compose()
    }

    /// The composition currently shown for the buffer: the selected row of
    /// the last parse. Returned for a keystroke ignored at the cap (#36) — no
    /// reparse is needed because the buffer did not change.
    fn current_composition(&self) -> String {
        // Never fall back to "": the TSF layer treats an empty preedit as a
        // cancel and resets, which would discard a full composition.
        self.selected_index
            .and_then(|i| self.last_candidates.get(i))
            .or_else(|| self.last_candidates.first())
            .cloned()
            .unwrap_or_else(|| self.english.clone())
    }

    /// Port of `DoBackspace`: pop one character from the buffer (if any) and
    /// reparse (empty return = buffer emptied; the TSF layer ends the
    /// composition). The PhoneticCache deliberately survives backspace
    /// (Delphi clears it only in `ResetDeadKey`).
    pub fn backspace(&mut self) -> String {
        if self.english.is_empty() {
            return String::new();
        }
        self.english.pop();
        if self.english.is_empty() {
            return String::new();
        }
        self.compose()
    }

    /// Port of `ResetDeadKey` (:1486-1504): clear the buffer AND the
    /// PhoneticCache; also clears the committed-word history — focus loss
    /// must not leave stale context behind.
    pub fn reset(&mut self) {
        self.english.clear();
        for slot in &mut self.phonetic_cache {
            *slot = None;
        }
        self.last_candidates.clear();
        self.history.clear();
        self.predicting = false;
    }

    /// Enter the `Predicting` state — the candidate list holds the LM's
    /// top successors of the last committed word. Fails (inert) when the
    /// switch is off, no LM is attached, the history is empty, or there are
    /// no predictions; classic typing is never gated on the state.
    pub fn enter_predicting(&mut self) -> bool {
        self.predicting = false;
        if self.options.predict && self.lm.is_some() && !self.history.is_empty() {
            let predictions = self.predict_next(PREDICTION_COUNT);
            if !predictions.is_empty() {
                self.last_candidates = predictions;
                self.selected_index = Some(0);
                self.manually_selected = false;
                self.predicting = true;
            }
        }
        self.predicting
    }

    /// Leave the Predicting state (Esc, any released key, focus loss).
    pub fn leave_predicting(&mut self) {
        self.predicting = false;
        self.last_candidates.clear();
        self.selected_index = None;
    }

    pub fn predicting(&self) -> bool {
        self.predicting
    }

    /// Whether the user explicitly moved the prediction selection (arrows,
    /// Tab, paging, click-select) since entry — the intent signal for
    /// Enter-pick vs Enter-release (#132).
    pub fn manually_selected(&self) -> bool {
        self.manually_selected
    }

    /// Top-`k` successors of the last committed word (the prediction
    /// primitive). Empty without an LM or history.
    pub fn predict_next(&self, k: usize) -> Vec<String> {
        match &self.lm {
            Some(lm) if !self.history.is_empty() => {
                let ctx: Vec<&str> = self.history.iter().map(|s| s.as_str()).collect();
                lm.successors(&ctx, k)
            }
            _ => Vec::new(),
        }
    }

    /// A prediction row was picked: insert `word + " "` (predictions chain
    /// a sentence), feed the history, re-enter with refreshed predictions.
    /// Chaining dies out when successors run out.
    pub fn pick_prediction(&mut self, idx: usize) -> Option<String> {
        if !self.predicting {
            return None;
        }
        let word = self.last_candidates.get(idx).cloned()?;
        self.commit(Some(&word));
        self.enter_predicting();
        Some(format!("{word} "))
    }

    /// The last up-to-two committed words, oldest first.
    pub fn history(&self) -> &std::collections::VecDeque<String> {
        &self.history
    }

    /// Commit bookkeeping: record the word that actually landed in the
    /// document, then clear the buffer + PhoneticCache like `reset()` — but
    /// KEEP the history (a real commit is context, not context loss).
    /// `None` (nothing landed) records nothing and still clears.
    pub fn commit(&mut self, committed: Option<&str>) {
        if let Some(w) = committed {
            if !w.is_empty() {
                if self.history.len() == 2 {
                    self.history.pop_front();
                }
                self.history.push_back(w.to_string());
            }
        }
        self.english.clear();
        for slot in &mut self.phonetic_cache {
            *slot = None;
        }
        self.last_candidates.clear();
    }

    /// Port of `ParseAndSend` (clsE2BCharBased.pas:1143-1292). Returns the
    /// default-selected candidate and fills `last_candidates` with the full
    /// preview list.
    fn compose(&mut self) -> String {
        // Safety net: composing implies the Predicting state is over (the
        // gate would otherwise release mid-word letters; TSF dismisses before
        // Char too).
        self.predicting = false;
        self.parser.with_jo_nukta(self.options.enable_jo_nukta);

        // T1 = convert with autocorrect ON, T2 = OFF (:1155-1158). T1 is
        // computed unconditionally — FAutoCorrect only matters at selection
        // time; empty dict → identical, second parse skipped.
        self.parser.set_autocorrect_enabled(true);
        let t1 = self.parser.convert(&self.english);
        let t2 = if self.autocorrect.is_empty() {
            t1.clone()
        } else {
            self.parser.set_autocorrect_enabled(false);
            self.parser.convert(&self.english)
        };

        // `ONLYCHAR` mode, `ShowPrevWindow='NO'`, or no database attached —
        // skips the dictionary entirely (:1174-1185).
        if self.options.phonetic_mode == PhoneticMode::OnlyChar
            || !self.options.show_prev_window
            || self.db.is_none()
        {
            let selected = if t1 != t2 && !self.options.autocorrect {
                t2.clone()
            } else {
                t1.clone()
            };
            let mut list = vec![t1.clone()];
            if t2 != t1 {
                list.push(t2.clone());
            }
            self.selected_index = list.iter().position(|c| *c == selected);
            self.last_candidates = list;
            self.manually_selected = false;
            return selected;
        }

        let (s_ignore, mid, e_ignore) = cut_text(&self.english);
        let mid_len = mid.chars().count();

        // The dictionary pipeline (:1188-1219).
        let mut w: Vec<String> = Vec::new();
        // Length of `w`'s classic-pipeline part - EVERYTHING before word
        // completion (the exact search, fuzzy-on-miss rows, add_suffix,
        // similar_sort, abbreviation and affix padding): word completion
        // appends after it, and SmartRank partitions on this boundary
        // (group-aware rank: G1 = classic rows, G2 = completions +
        // non-dictionary transliterations).
        let mut classic_len = 0usize;
        if (1..=MAX_ENGLISH_LENGTH).contains(&mid_len) {
            // Unreachable-panic proof (#66): compose() early-returns on
            // self.db.is_none() above, so Some is guaranteed here.
            let db = self.db.as_ref().expect("checked above");
            let mut results = match &self.phonetic_cache[mid_len] {
                Some((eng, results)) if eng == &mid => results.clone(),
                _ => {
                    // #78 divergence: the search pattern drops the
                    // standalone-এ route of the `a`-class, so a row that only
                    // matches because `a` could yield এ (ভএল for `valo`) is
                    // not offered for this input; `voel`/`bhoel` still reach
                    // it through the `e`-route.
                    let mut r = regex_and_search_without_standalone_e(&mid, db);
                    fix_zwnj_zwj(&mut r);
                    self.phonetic_cache[mid_len] = Some((mid.clone(), r.clone()));
                    r
                }
            };
            // Fuzzy-on-miss: the exact search found NOTHING — dictionary
            // rows within a bounded Levenshtein distance of the typed word's
            // Bangla (T2, never the Latin buffer). Off / exact hits / single
            // letters → classic path byte-identical.
            if results.is_empty() && self.options.fuzzy_match && mid_len > 1 {
                let max_dist = if mid_len > 4 { 2 } else { 1 };
                results.extend(
                    fuzzy_and_search(&t2, &mid, db, max_dist)
                        .into_iter()
                        .map(|(_, w)| w),
                );
            }
            self.add_suffix(&mid, &mut results);
            // SimilarSort runs against T2 (the autocorrect-OFF conversion).
            similar_sort(&t2, &mut results);
            if let Some(abbr) = abbreviation_convert(&mid) {
                results.push(abbr);
            }
            self.pad_results(&s_ignore, &e_ignore, &mut results);
            w = results;
            classic_len = w.len();

            // Word completion: full dictionary words extending the typed
            // prefix, appended AFTER the exact rows so the default selection
            // stays classic; LM-ranked when an LM is attached.
            if self.options.word_completion && mid_len > 1 {
                // fresh borrow — pad_results above took &mut self
                // Unreachable-panic proof (#66): same compose() db.is_none()
                // guard as the block above covers this path too.
                let db = self.db.as_ref().expect("checked above");
                // budget = target minus the classic rows already present;
                // long exact lists simply get no completions.
                let reserved = 1 + usize::from(t2 != t1) + w.len() + 1;
                let budget = COMPLETION_LIST_TARGET
                    .saturating_sub(reserved)
                    .min(COMPLETION_MAX_ROWS);
                if budget > 0 {
                    let comps = completion_search(&mid, db, self.lm.as_deref(), &w, budget);
                    w.extend(comps);
                }
            }
        }

        // The preview list (:1160-1172, :1224-1231): T1 (+T2), dictionary
        // items not equal to either, then the raw English as the last option.
        let mut list = vec![t1.clone()];
        if t2 != t1 {
            list.push(t2.clone());
        }
        for item in &w {
            if *item != t1 && *item != t2 {
                list.push(item.clone());
            }
        }
        // RestoreSavedCandidate (OUR extension): inject the remembered pick
        // before the raw-English row so the override below can select it;
        // off = classic's contains() gate stands.
        if self.options.restore_saved_candidate && self.options.save_candidate {
            if let Some(saved) = self.candidate_dict.get(&mid) {
                // #162: the raw-English row is pushed unconditionally just
                // below, so injecting a saved pick equal to it would list it
                // twice. (Off path never reaches this block.)
                if saved != &self.english && !list.contains(saved) {
                    list.push(saved.clone());
                }
            }
        }
        list.push(self.english.clone());

        // SmartRank (default OFF, issue #6): with an LM attached, rank the
        // WHOLE Bengali preview list by LM weight and make row 0 the default
        // selection (#25).
        // The raw-English row never ranks (it stays last), and a single
        // letter keeps classic SelectFirstItem = T1 (:1242). Off or no LM →
        // classic order and the classic precedence table stay
        // byte-identical. The phonetic_cache slot contract is untouched:
        // it stores raw exact matches, never this reranked view.
        let lm = if self.options.smart_rank && mid_len > 1 {
            self.lm.as_ref()
        } else {
            None
        };
        let lm_ordered = lm.is_some();
        // #47: when autocorrect actually changed the conversion (T1 != T2) the
        // classic precedence table lets T1 beat the dictionary, so SmartRank
        // must not demote it. Pull T1 out, rank the rest, reinsert it first.
        // The pin also requires the autocorrect OPTION: with it off the
        // dictionary may still change T1, but classic selects T2.
        // No fire (T1 == T2) or SmartRank off → the old path, byte-identical.
        let pin_autocorrect = lm_ordered && self.options.autocorrect && t1 != t2;
        if let Some(lm) = lm {
            let prev = self.history.back().map(|s| s.as_str());
            // The raw-English row is always last (pushed just above).
            let english = list.pop().expect("the raw-English row is always present");
            let pinned = if pin_autocorrect {
                // T1 is inserted at the head earlier in this function, so
                // the position always exists today; but this runs in the
                // IME's per-keystroke path, where a panic is worse than a
                // demotion. Broken invariant → fall back to the unpinned
                // ranking (debug builds still assert it, #59 review).
                let pos = list.iter().position(|c| *c == t1);
                debug_assert!(pos.is_some(), "T1 heads the preview list");
                pos.map(|p| list.remove(p))
            } else {
                None
            };
            // Group-aware rank: G1 = the classic pipeline's rows for the
            // buffer (everything before completions - a row is G1 iff it is
            // one of w[..classic_len]; T1/T2 qualify iff they equal one),
            // G2 = everything else (completion rows and non-dictionary
            // T1/T2 transliterations). Note G1 is the whole classic output,
            // not only strict exact-search hits: with FuzzyMatch on, fuzzy
            // rows are G1 too.
            // Each group is LM-ranked with the same scoring (stable, so ties
            // keep classic order), then G1 precedes G2: a completion can
            // never outrank the direct transliteration (`fiks` -> ফিক্স)
            // while a junk T1 still cannot jump above the classic rows.
            // String equality against those rows is the membership test -
            // the rows are few and the boundary is classic_len.
            let classic_rows = &w[..classic_len];
            let (mut g1, mut g2): (Vec<String>, Vec<String>) = list
                .into_iter()
                .partition(|c| classic_rows.iter().any(|e| e == c));
            g1 = smartrank_rank(lm.as_ref(), prev, self.options.lm_bigram_weight, g1);
            g2 = smartrank_rank(lm.as_ref(), prev, self.options.lm_bigram_weight, g2);
            g1.extend(g2);
            list = g1;
            if let Some(pinned) = pinned {
                list.insert(0, pinned);
            }
            list.push(english);
        }

        // Default selection (:1234-1283) — the classic precedence table, with
        // the CandidateDict override on top (:1234-1237): a remembered choice
        // wins over EVERYTHING, resolved SelectItem-style (:596-607) with a
        // first-item fallback.
        let mut selected = if lm_ordered {
            // The list is LM-ordered: row 0 is the best-scoring Bengali row.
            list[0].clone()
        } else if w.is_empty() || mid_len == 1 {
            // SelectFirstItem = T1 (no dictionary candidates or single letter).
            t1.clone()
        } else if t1 != t2 && self.options.autocorrect {
            // Autocorrect beats the dictionary when the two conversions differ.
            t1.clone()
        } else if self.options.phonetic_mode == PhoneticMode::Dict {
            w[0].clone()
        } else {
            t2.clone()
        };
        if self.options.save_candidate {
            if let Some(saved) = self.candidate_dict.get(&mid) {
                selected = if list.contains(saved) {
                    saved.clone()
                } else {
                    list[0].clone()
                };
            }
        }
        self.selected_index = list.iter().position(|c| *c == selected);
        self.last_candidates = list;
        self.manually_selected = false; // :1291
        selected
    }

    /// `frmPrevW.SelectNextItem` (:614-629) — advance with wrap-around;
    /// manual selections are remembered in the CandidateDict when
    /// `SaveCandidate` is on.
    pub fn select_next(&mut self) -> Option<String> {
        self.select_step(1)
    }

    /// `frmPrevW.SelectPrevItem` (:644-659) — retreat with wrap-around.
    pub fn select_prev(&mut self) -> Option<String> {
        self.select_step(-1)
    }

    fn select_step(&mut self, dir: i32) -> Option<String> {
        let len = self.last_candidates.len();
        if len == 0 {
            return None;
        }
        // Delphi: `I := ItemIndex; if I < 0 then I := 0` before stepping.
        let cur = self.selected_index.unwrap_or(0) as i32;
        let mut next = cur + dir;
        if next < 0 {
            next = len as i32 - 1;
        }
        if next >= len as i32 {
            next = 0;
        }
        self.select_candidate(next as usize)
    }

    /// `ListClick → SelectCandidate` (ufrmPrevW.pas:502-505,
    /// clsE2BCharBased.pas:1536-1541) by index, plus persistence for manual
    /// selections. Returns the newly selected candidate.
    pub fn select_candidate(&mut self, idx: usize) -> Option<String> {
        let item = self.last_candidates.get(idx).cloned()?;
        self.selected_index = Some(idx);
        self.manually_selected = true;
        if self.options.save_candidate {
            let (_, mid, _) = cut_text(&self.english);
            if !mid.trim().is_empty() {
                self.candidate_dict.insert(mid, item.clone());
            }
        }
        Some(item)
    }

    /// The preview-window key-claim gate: `List.Count > 1 and EnglishT <> ''`
    /// (clsE2BCharBased.pas:1052/:1068/:1419).
    pub fn is_selectable(&self) -> bool {
        self.last_candidates.len() > 1 && !self.english.is_empty()
    }

    /// Port of `AddSuffix` (clsE2BCharBased.pas:125-177): splice a recognized
    /// English suffix onto the CACHED stem results — never revalidated
    /// against the regex (faithful quirk); ends sorted + deduplicated
    /// (Delphi `Sorted := True; Duplicates := dupIgnore`).
    fn add_suffix(&self, mid: &str, results: &mut Vec<String>) {
        let chars: Vec<char> = mid.chars().collect();
        let ilen = chars.len();
        // Classic sets `rList.Sorted := True; Duplicates := dupIgnore` BEFORE
        // the `if iLen >= 2` guard (clsE2BCharBased.pas:133-136): every
        // middle ends sorted + deduplicated, one-char included. The splice
        // loop is what the guard protects — not the list flags.
        if ilen >= 2 {
            let mut temp: Vec<String> = Vec::new();
            // Delphi `for J := 2 to iLen`: each tail `MidStr(mid, J, iLen)`.
            for j in 2..=ilen {
                let is_suffix: String = chars[j - 1..].iter().collect::<String>().to_lowercase();
                let Some(b_suffix) = self.suffix.get(&is_suffix) else {
                    continue;
                };
                // to_lowercase can EXPAND ('İ' → "i" + combining dot, 2 chars),
                // so the expanded suffix may be longer than the middle it came
                // from. Underflowing here indexed phonetic_cache out of bounds.
                let Some(stem_len) = ilen.checked_sub(is_suffix.chars().count()) else {
                    continue;
                };
                if let Some((_, stem_results)) =
                    self.phonetic_cache.get(stem_len).and_then(Option::as_ref)
                {
                    for stem in stem_results {
                        temp.push(splice_suffix(stem, b_suffix));
                    }
                }
            }
            results.append(&mut temp);
        }
        results.sort();
        results.dedup();
    }

    /// Port of `PadResults` (:1125-1139): wrap every candidate in the parser
    /// conversion of the CutText-ignored affixes (with autocorrect off).
    fn pad_results(&mut self, s_ignore: &str, e_ignore: &str, results: &mut [String]) {
        self.parser.set_autocorrect_enabled(false);
        let b_start = self.parser.convert(s_ignore);
        let b_end = self.parser.convert(e_ignore);
        for item in results.iter_mut() {
            *item = format!("{b_start}{item}{b_end}");
        }
    }

    /// `is_key_needed(vk, wchar, composing)`: the per-key gate deciding
    /// `pfEaten` — identical in `OnTestKeyDown` and `OnKeyDown`. Mirrors
    /// `MyProcessVKeyDown`: claims letters/digits/numpad/OEM/VK_INSERT and
    /// Backspace-while-composing; navigation and Space/Tab/Return pass
    /// through (they commit/cancel in the TSF layer).
    pub fn is_key_needed(&self, vk: u32, wchar: char, composing: bool) -> bool {
        // Predicting: TYPING WINS — every phonetic key (letters AND
        // digits) dismisses and starts the next word. Picking is explicit:
        // Enter inserts the SELECTED row only when the user navigated the
        // strip (`manually_selected`); a passive strip releases Enter to
        // the app. Esc dismisses; only space/backspace/caret-Left/Right
        // (and passive Enter) pass (and dismiss).
        if self.predicting {
            return match vk {
                0x26 | 0x28 => true, // Up / Down: move the selection
                // Enter: insert the selected row ONLY when the user
                // navigated the strip; a passive strip (just entered by a
                // Space commit) must release Enter to the app — chat-send
                // must not be hijacked by a strip the user never touched (#132).
                0x0D => self.manually_selected,
                0x09 => true,        // Tab: cycle
                0x21 | 0x22 => true, // PageUp / PageDown
                0x1B => true,        // Esc: dismiss
                // Digit row + the full phonetic claim: dismiss + start a
                // word with that character (TSF routes).
                0x30..=0x39 | 0x41..=0x5A | 0x60..=0x6F | 0xBA..=0xC0 | 0xDB..=0xDE | 0x2D => true,
                // Touch keyboard / VK_PACKET: decide by the produced char,
                // same rule as the classic gate below.
                _ => matches!(vk, vk::VK_PACKET) && (0x21..=0x7E).contains(&(wchar as u32)),
            };
        }
        match vk {
            // Digit row: eat the WHOLE row, shifted or not — shifted symbols
            // (!@#$… ) must be committed by the TIP, never passed to a
            // possibly-Bengali base layout (the parser converts `$`→৳,
            // `^`→ঁ, the rest literally).
            0x30..=0x39 => true,
            0x41..=0x5A | 0x60..=0x6F | 0xBA..=0xC0 | 0xDB..=0xDE => true,
            // VK_INSERT is swallowed by Avro (Block := True, no output).
            0x2D => true,
            // Backspace shrinks the buffer while composing.
            0x08 => !self.english.is_empty() || composing,
            // T5 navigation (clsE2BCharBased.pas:1050-1113/:1415-1440):
            // UP/DOWN while the preview list is selectable, TAB also gated
            // by TabBrowsing, ESC while mid-word (commit-and-stay).
            0x26 | 0x28 => self.is_selectable(),
            // T5: PageUp/PageDown page the candidate list (same selectability
            // gate as the arrows; view follows the selection).
            0x21 | 0x22 => self.is_selectable(),
            0x09 => self.options.tab_browsing && self.is_selectable(),
            0x1B => !self.english.is_empty(),
            // Touch keyboard / VK_PACKET: decide by the produced character.
            // Avro claims every printable ASCII key except space (0x20).
            _ => matches!(vk, vk::VK_PACKET) && (0x21..=0x7E).contains(&(wchar as u32)),
        }
    }
}

/// SmartRank rerank: reorder candidate rows by LM weight — score
/// `ln(uni+1) + β·ln(bi+1)`; equal scores keep the input (classic) order via
/// the stable sort. The engine calls it with the whole Bengali preview list
/// (the raw-English row is excluded by the caller). The G3 benchmark
/// (`tests/tier0_benchmark.rs`) calls it directly on scan-stage results and on a
/// 1000-row stress slice, so that benchmark measures THIS rank function's
/// cost on candidate sets of realistic size — it does not reproduce the
/// shipped list composition (completions, restored rows, T1/T2 dedupe).
pub fn smartrank_rank(
    lm: &dyn LanguageModel,
    prev: Option<&str>,
    bigram_weight: f32,
    candidates: Vec<String>,
) -> Vec<String> {
    let mut keyed: Vec<(f64, String)> = candidates
        .into_iter()
        .map(|c| {
            let uni = f64::from(lm.unigram(&c));
            let bi = prev.map_or(0.0, |p| f64::from(lm.bigram(p, &c)));
            (
                (uni + 1.0).ln() + f64::from(bigram_weight) * (bi + 1.0).ln(),
                c,
            )
        })
        .collect();
    keyed.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    keyed.into_iter().map(|(_, c)| c).collect()
}

/// Port of `CutText` (clsE2BCharBased.pas:220-299): split the buffer into
/// (leading ignorables, middle, trailing ignorables). Faithful asymmetry:
/// a leading `:` breaks the scan (:251) while a trailing `:` IS ignorable
/// (:283-284).
fn cut_text(input: &str) -> (String, String, String) {
    fn ignorable(c: char) -> bool {
        matches!(
            c,
            '~' | '!'
                | '@'
                | '#'
                | '%'
                | '&'
                | '*'
                | '('
                | ')'
                | '-'
                | '_'
                | '='
                | '+'
                | '['
                | ']'
                | '{'
                | '}'
                | '\''
                | '"'
                | ';'
                | '<'
                | '>'
                | '/'
                | '?'
                | '|'
                | '\\'
                | '.'
                | ','
                | '`'
        )
    }
    let chars: Vec<char> = input.chars().collect();
    let mut p = 0;
    for &c in &chars {
        if c == ':' || !ignorable(c) {
            break;
        }
        p += 1;
    }
    let mut q = 0;
    for &c in chars.iter().rev() {
        if q >= chars.len() - p {
            break;
        }
        if !ignorable(c) && c != ':' {
            break;
        }
        q += 1;
    }
    let s: String = chars[..p].iter().collect();
    let m: String = chars[p..chars.len() - q].iter().collect();
    let e: String = chars[chars.len() - q..].iter().collect();
    (s, m, e)
}

/// One AddSuffix splice (clsE2BCharBased.pas:149-163): a vowel-final stem
/// taking a kar-initial suffix gets য় inserted; ৎ and ং finals are replaced
/// by ত and ঙ; else concatenation (`IsVowel` includes kars,
/// BanglaChars.pas:194).
fn splice_suffix(stem: &str, b_suffix: &str) -> String {
    let last = stem.chars().last();
    let suffix_starts_kar = b_suffix.chars().next().is_some_and(is_kar);
    match last {
        Some(c) if is_vowel(c) && suffix_starts_kar => format!("{stem}{B_Y}{b_suffix}"),
        Some(B_KHANDATTA) => {
            let stripped = &stem[..stem.len() - B_KHANDATTA.len_utf8()];
            format!("{stripped}{B_T}{b_suffix}")
        }
        Some(B_ANUSHAR) => {
            let stripped = &stem[..stem.len() - B_ANUSHAR.len_utf8()];
            format!("{stripped}{B_NGA}{b_suffix}")
        }
        _ => format!("{stem}{b_suffix}"),
    }
}

/// Port of `TAbbreviation.CheckConvert` (clsAbbreviation.pas:35-94): an
/// ALL-CAPS input expands to the spoken letter names (A→এ … Z→জেড), digits
/// to Bangla digits; anything lowercase is not an abbreviation.
fn abbreviation_convert(mid: &str) -> Option<String> {
    let t = mid.trim();
    if t.is_empty() || t.to_uppercase() != t {
        return None;
    }
    let mut out = String::new();
    for c in t.chars() {
        match c {
            'A' => out.push(B_E),
            'B' => out.push_str(&format!("{B_B}{B_IKAR}")),
            'C' => out.push_str(&format!("{B_S}{B_IKAR}")),
            'D' => out.push_str(&format!("{B_DD}{B_IKAR}")),
            'E' => out.push(B_I),
            'F' => out.push_str(&format!("{B_E}{B_PH}")),
            'G' => out.push_str(&format!("{B_J}{B_IKAR}")),
            'H' => out.push_str(&format!("{B_E}{B_I}{B_C}")),
            'I' => out.push_str(&format!("{B_AA}{B_I}")),
            'J' => out.push_str(&format!("{B_J}{B_EKAR}")),
            'K' => out.push_str(&format!("{B_K}{B_EKAR}")),
            'L' => out.push_str(&format!("{B_E}{B_L}")),
            'M' => out.push_str(&format!("{B_E}{B_M}")),
            'N' => out.push_str(&format!("{B_E}{B_N}")),
            'O' => out.push(B_O),
            'P' => out.push_str(&format!("{B_P}{B_IKAR}")),
            'Q' => out.push_str(&format!("{B_K}{B_IKAR}{B_U}")),
            'R' => out.push_str(&format!("{B_AA}{B_R}")),
            'S' => out.push_str(&format!("{B_E}{B_S}")),
            'T' => out.push_str(&format!("{B_TT}{B_IKAR}")),
            'U' => out.push_str(&format!("{B_I}{B_U}")),
            'V' => out.push_str(&format!("{B_BH}{B_IKAR}")),
            'W' => out.push_str(&format!("{B_DD}{B_B}{B_HASANTA}{B_L}{B_IKAR}{B_U}")),
            'X' => out.push_str(&format!("{B_E}{B_K}{B_HASANTA}{B_S}")),
            'Y' => out.push_str(&format!("{B_O}{B_Y}{B_AAKAR}{B_I}")),
            'Z' => out.push_str(&format!("{B_J}{B_EKAR}{B_DD}")),
            '0' => out.push(B_0),
            '1' => out.push(B_1),
            '2' => out.push(B_2),
            '3' => out.push(B_3),
            '4' => out.push(B_4),
            '5' => out.push(B_5),
            '6' => out.push(B_6),
            '7' => out.push(B_7),
            '8' => out.push(B_8),
            '9' => out.push(B_9),
            // Other characters (punctuation) pass through unchanged.
            _ => out.push(c),
        }
    }
    Some(out)
}

/// Stateless search lane for `ITfFnSearchCandidateProvider`: dictionary
/// candidates for a bare query with ZERO typing state touched — a throwaway
/// engine per call. Pipeline = compose()'s dictionary block minus
/// `pad_results`/`similar_sort` (their inputs are empty/identical here);
/// no raw English, dups/empties dropped, capped at 10 (MS guidance).
pub fn search_candidates(query: &str, db: WordDb) -> Vec<String> {
    if query.is_empty()
        || query.len() > MAX_ENGLISH_LENGTH
        || !query
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'\'' | b'`' | b'.'))
    {
        return Vec::new();
    }
    let (_s_ignore, mid, _e_ignore) = cut_text(query);
    if mid.is_empty() {
        return Vec::new();
    }
    let mut engine = Engine::new(EngineOptions::default());
    engine.attach_db(db);
    engine.parser.set_autocorrect_enabled(true);
    let t1 = engine.parser.convert(&mid);
    let mut results = vec![t1];
    let mid_len = mid.chars().count();
    if (1..=MAX_ENGLISH_LENGTH).contains(&mid_len) {
        // Stateless stem cache: `add_suffix` consults phonetic_cache[stem_len],
        // which the typing path fills from typed history — pre-compute the
        // stem search for every suffix-tail ("bhaier" needs the "bhai" slot
        // to splice ভাইয়ের).
        let chars: Vec<char> = mid.chars().collect();
        for j in 2..=chars.len() {
            let tail: String = chars[j - 1..].iter().collect::<String>().to_lowercase();
            if !engine.suffix.contains_key(&tail) {
                continue;
            }
            let stem: String = chars[..j - 1].iter().collect();
            let stem_len = stem.chars().count();
            if (1..=MAX_ENGLISH_LENGTH).contains(&stem_len)
                && engine.phonetic_cache[stem_len].is_none()
            {
                // Unreachable-panic proof (#66): attach_db(db) above moved
                // the owned WordDb into engine.db (unconditional Some).
                // #78 divergence: same a-route-free pattern as the typing
                // path — the search lane must not offer the `a`-route-only
                // rows either.
                let mut r = regex_and_search_without_standalone_e(
                    &stem,
                    engine.db.as_ref().expect("attached above"),
                );
                fix_zwnj_zwj(&mut r);
                engine.phonetic_cache[stem_len] = Some((stem, r));
            }
        }
        // Unreachable-panic proof (#66): attach_db(db) above moved the owned
        // WordDb into engine.db (unconditional Some).
        let mut r = regex_and_search_without_standalone_e(
            &mid,
            engine.db.as_ref().expect("attached above"),
        );
        fix_zwnj_zwj(&mut r);
        engine.add_suffix(&mid, &mut r);
        if let Some(abbr) = abbreviation_convert(&mid) {
            r.push(abbr);
        }
        results.extend(r);
    }
    filter_search_results(query, results)
}

/// Search-lane filter: order-preserving dedup, drop raw reading + empties,
/// cap 10.
fn filter_search_results(raw: &str, results: Vec<String>) -> Vec<String> {
    const MAX_SEARCH_CANDIDATES: usize = 10;
    let mut seen = std::collections::HashSet::new();
    results
        .into_iter()
        .filter(|c| !c.is_empty() && c.as_str() != raw && seen.insert(c.clone()))
        .take(MAX_SEARCH_CANDIDATES)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bangla::{B_DARI, B_IKAR, B_J, B_K, B_NUKTA};

    fn eng() -> Engine {
        Engine::new(EngineOptions::default())
    }

    #[test]
    fn commit_history_caps_at_two_and_reset_clears() {
        // The TSF commit path records the landed word; focus-loss reset()
        // clears the context instead of recording it.
        let mut e = eng();
        e.commit(Some("one"));
        e.commit(Some("two"));
        let got: Vec<&str> = e.history().iter().map(|s| s.as_str()).collect();
        assert_eq!(got, vec!["one", "two"]);
        e.commit(Some("three")); // cap 2 — the oldest drops
        let got: Vec<&str> = e.history().iter().map(|s| s.as_str()).collect();
        assert_eq!(got, vec!["two", "three"]);
        e.commit(None); // nothing landed: no record, buffer still cleared
        e.commit(Some("")); // empty word: no record
        let got: Vec<&str> = e.history().iter().map(|s| s.as_str()).collect();
        assert_eq!(got, vec!["two", "three"]);
        assert!(e.buffer().is_empty());
        e.reset();
        assert!(e.history().is_empty());
    }

    /// Hermetic temp DB: word tables + a Suffix table, seeded with values the
    /// REAL Database.db3 returns for the same inputs (Delphi-grounded goldens).
    fn temp_db(tables: &[(&str, &[&str])], suffix: &[(&str, &str)]) -> WordDb {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "avro_engine_test_{}_{}.db3",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_file(&path);
        let conn = rusqlite::Connection::open(&path).unwrap();
        for (table, words) in tables {
            conn.execute_batch(&format!("CREATE TABLE \"{table}\" (Words TEXT);"))
                .unwrap();
            for w in *words {
                conn.execute(
                    &format!("INSERT INTO \"{table}\" (Words) VALUES (?1)"),
                    rusqlite::params![w],
                )
                .unwrap();
            }
        }
        if !suffix.is_empty() {
            conn.execute_batch("CREATE TABLE Suffix (English TEXT, Bangla TEXT);")
                .unwrap();
            for (en, bn) in suffix {
                conn.execute(
                    "INSERT INTO Suffix (English, Bangla) VALUES (?1, ?2)",
                    rusqlite::params![en, bn],
                )
                .unwrap();
            }
        }
        drop(conn);
        WordDb::open(&path).unwrap()
    }

    fn type_word(e: &mut Engine, word: &str) -> String {
        let mut out = String::new();
        for ch in word.chars() {
            out = e.translate(ch);
        }
        out
    }

    #[test]
    fn search_lane_returns_t1_then_dictionary_minus_raw() {
        // T1 (pure conversion) first, then dictionary rows; the raw English
        // reading is NEVER returned. Single DB row == T1, so the result
        // dedups to exactly the conversion.
        let db = temp_db(&[("A", &["আমি"])], &[]);
        assert_eq!(search_candidates("ami", db), vec!["আমি".to_string()]);
    }

    #[test]
    fn search_lane_splices_suffix_like_the_typing_pipeline() {
        // "bhaier" → both splices present (ভাইয়ের via the vowel-final য়
        // quirk), no raw reading.
        let db = temp_db(&[("B", &["বহাই", "ভাই"])], &[("er", "ের")]);
        let got = search_candidates("bhaier", db);
        assert!(got.contains(&format!("ভাই{B_Y}ের")), "got={got:?}");
        assert!(got.contains(&format!("বহাই{B_Y}ের")), "got={got:?}");
        assert!(!got.iter().any(|c| c == "bhaier"));
    }

    #[test]
    fn search_lane_gates_charset_and_length() {
        // WordDb is consumed per call (fresh connection at the provider too).
        assert!(search_candidates("", temp_db(&[("A", &["আমি"])], &[])).is_empty());
        assert!(
            search_candidates("ami!", temp_db(&[("A", &["আমি"])], &[])).is_empty(),
            "symbols rejected"
        );
        assert!(
            search_candidates("আমি", temp_db(&[("A", &["আমি"])], &[])).is_empty(),
            "non-ASCII rejected"
        );
        assert!(
            search_candidates(&"a".repeat(51), temp_db(&[("A", &["আমি"])], &[])).is_empty(),
            "over MAX_ENGLISH_LENGTH rejected"
        );
    }

    #[test]
    fn search_filter_dedups_caps_and_drops_raw_and_empty() {
        // Pure filter (MS guidance ~10; owltype: no raw reading, no dups,
        // no empties). First-occurrence order preserved.
        let items: Vec<String> = [
            "আমি",
            "ami",
            "",
            "আমি",
            "অ",
            "আ",
            "ই",
            "এ",
            "উ",
            "খ",
            "গ",
            "ঘ",
            "ঙ",
            "চ",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let got = filter_search_results("ami", items);
        // 11 valid uniques (আমি,অ,আ,ই,এ,উ,খ,গ,ঘ,ঙ,চ) → cap 10.
        assert_eq!(got.len(), 10);
        assert!(!got.contains(&"ami".to_string()));
        assert_eq!(got[0], "আমি");
        assert_eq!(got[1], "অ", "first-occurrence order preserved");
        assert_eq!(got[9], "ঙ");
    }

    #[test]
    fn options_default_to_avro_compatible_values() {
        let o = EngineOptions::default();
        assert!(o.vowel_formating);
        assert!(!o.old_style_reph);
        assert!(!o.enable_jo_nukta);
        assert!(o.pipe_to_dot);
        // Avro's registry default is 'CHAR' (uRegistrySettings.pas:164/:323).
        assert_eq!(o.phonetic_mode, PhoneticMode::Char);
        assert!(o.autocorrect);
    }

    #[test]
    fn product_defaults_are_the_classic_base_plus_the_documented_overrides() {
        // §product-defaults: a fresh install/reset differs from the
        // classic-faithful test base in exactly these four values (the
        // SmartRank/next-word/word-completion trio stays OFF, issue #6).
        // Whole-struct compare: any new field that changes one side fails.
        let expected = EngineOptions {
            phonetic_mode: PhoneticMode::Dict,
            old_style_reph: true,
            numpad_bangla: true,
            restore_saved_candidate: true,
            ..EngineOptions::default()
        };
        assert_eq!(EngineOptions::product_defaults(), expected);
    }

    /// The canonical `PhoneticMode` string parser (issue #104): trims, then
    /// matches DICT/CHAR/ONLYCHAR case-insensitively. All three former
    /// hand-rolled readers (config persist, tsf settings, parser-capi) route
    /// through this — the drift trap that started the audit.
    #[test]
    fn phonetic_mode_parse_is_trim_insensitive_and_canonical() {
        use std::str::FromStr;
        assert_eq!(PhoneticMode::from_str("DICT"), Ok(PhoneticMode::Dict));
        assert_eq!(PhoneticMode::from_str("char"), Ok(PhoneticMode::Char));
        assert_eq!(
            PhoneticMode::from_str(" OnlyChar "),
            Ok(PhoneticMode::OnlyChar)
        );
        assert_eq!(PhoneticMode::from_str("Dict"), Ok(PhoneticMode::Dict));
        assert!(PhoneticMode::from_str("dict ").is_ok(), "trailing ws trims");
        assert!(PhoneticMode::from_str("").is_err());
        assert!(PhoneticMode::from_str("garbage").is_err());
        assert!(PhoneticMode::from_str("DICTX").is_err());
    }

    #[test]
    fn translate_composes_buffer_incrementally() {
        let mut e = eng();
        assert_eq!(e.translate('a'), "আ");
        assert_eq!(e.translate('m'), "আম");
        assert_eq!(e.translate('i'), "আমি");
    }

    #[test]
    fn conjuncts_form_incrementally() {
        // Conjuncts form live as each letter is typed, not only at word end —
        // the engine reparses the whole buffer each key.
        let mut e = eng();
        assert_eq!(e.translate('a'), "আ");
        assert_eq!(e.translate('b'), "আব");
        assert_eq!(e.translate('d'), "আব্দ"); // conjunct ব্দ forms on 'd'
        assert_eq!(e.translate('u'), "আব্দু");
        assert_eq!(e.translate('l'), "আব্দুল");
    }

    #[test]
    fn conjunct_formation_various() {
        let cases: &[(&str, &str)] = &[
            ("kt", "ক্ত"),
            ("bd", "ব্দ"),
            ("nd", "ন্দ"),
            ("nt", "ন্ত"),
            ("kr", "ক্র"),
            ("jukt", "জুক্ত"),
        ];
        for (input, expected) in cases {
            let mut e = eng();
            let mut out = String::new();
            for ch in input.chars() {
                out = e.translate(ch);
            }
            assert_eq!(out.as_str(), *expected, "input {input:?}");
        }
    }

    #[test]
    fn backspace_removes_last_english_char() {
        let mut e = eng();
        e.translate('a');
        e.translate('m');
        assert_eq!(e.backspace(), "আ");
        assert_eq!(e.backspace(), "");
    }

    /// Backspace pops one ENGLISH char and re-derives the Bangla; there is
    /// NO আ→অ degradation (classic DoBackspace :333-350 resets + passes
    /// through). §engine-quirks.
    #[test]
    fn single_char_backspace_deletes_never_degrades_to_orthographic_vowel() {
        let mut e = eng();
        assert_eq!(e.translate('a').as_str(), "আ"); // a = আ, not অ
        assert_eq!(e.backspace(), ""); // buffer empty → all Bangla gone
        assert!(e.buffer().is_empty());
        // অ is a different keystroke: word-initial `o` (smallO rule).
        assert_eq!(e.translate('o').as_str(), "অ");
    }

    #[test]
    fn reset_clears_buffer() {
        let mut e = eng();
        e.translate('a');
        e.reset();
        assert!(e.buffer().is_empty());
        assert_eq!(e.translate('k'), "ক");
    }

    #[test]
    fn key_gate_claims_phonetic_keys_only() {
        let e = eng();
        assert!(e.is_key_needed(0x41, 'a', false)); // 'A'
        assert!(e.is_key_needed(0x30, '0', false)); // '0'
        assert!(e.is_key_needed(vk::VK_OEM_PERIOD, '.', false));
        assert!(e.is_key_needed(vk::VK_NUMPAD0, '0', false));
        // Whole digit row is claimed, shifted or not — shifted symbols must be
        // committed by the TIP, never passed to a possibly-Bengali base layout.
        assert!(e.is_key_needed(0x31, '!', false));
        assert!(e.is_key_needed(0x34, '$', false));
        assert!(e.is_key_needed(0x36, '^', false));
        assert!(e.is_key_needed(0x39, '(', false));
        assert!(!e.is_key_needed(vk::VK_SPACE, ' ', false));
        assert!(!e.is_key_needed(vk::VK_RETURN, '\r', false));
        assert!(!e.is_key_needed(0x25, '\0', false)); // VK_LEFT
        assert!(!e.is_key_needed(0x2E, '\0', false)); // VK_DELETE
    }

    #[test]
    fn key_gate_backspace_only_while_composing() {
        let e = eng();
        assert!(!e.is_key_needed(vk::VK_BACK, '\u{8}', false));
        let mut e = eng();
        e.translate('a');
        assert!(e.is_key_needed(vk::VK_BACK, '\u{8}', false));
        assert!(e.is_key_needed(vk::VK_BACK, '\u{8}', true));
    }

    #[test]
    fn key_gate_pages_only_when_selectable() {
        // PageUp/PageDown: claimed only while the preview list is selectable.
        let e = eng();
        assert!(!e.is_key_needed(0x21, '\0', false)); // VK_PRIOR, no candidates
        assert!(!e.is_key_needed(0x22, '\0', false)); // VK_NEXT
        let mut e = eng();
        e.translate('a');
        // Single candidate (len <= 1) is NOT selectable.
        assert!(!e.is_key_needed(0x21, '\0', true));
        assert!(!e.is_key_needed(0x22, '\0', true));
        let mut e = eng();
        e.attach_db(temp_db(&[("B", &["বাক", "বাঁক"])], &[]));
        e.translate('b');
        assert!(e.is_selectable());
        assert!(e.is_key_needed(0x21, '\0', true));
        assert!(e.is_key_needed(0x22, '\0', true));
    }

    #[test]
    fn autocorrect_flag_gates_dict_use() {
        let mut e = eng();
        e.with_autocorrect(Autocorrect::parse("ami আমি\n"));
        assert_eq!(e.translate('a').as_str(), "আ");
        assert_eq!(e.translate('m').as_str(), "আম");
        assert_eq!(e.translate('i').as_str(), "আমি");
    }

    #[test]
    fn jo_nukta_default_off_gives_plain_ja() {
        // Avro's EnableJoNukta registry default is 'NO', so Shift+J is জ.
        let mut e = eng();
        assert_eq!(e.translate('J'), format!("{B_J}"));
        // Opting in (runtime config) reproduces জ় via the compose()-time sync.
        e.options.enable_jo_nukta = true;
        e.reset();
        assert_eq!(e.translate('J'), format!("{B_J}{B_NUKTA}"));
    }

    #[test]
    fn pipe_to_dot_types_period_when_enabled() {
        // PipeToDot (Avro default 'YES'): `|` feeds the parser ".`", which
        // Dot() collapses to a literal period (plain '.' gives a dāri).
        // §engine-quirks.
        let mut e = eng();
        assert_eq!(e.translate('|'), ".");
        // Mid-word: "k|" -> ক. (the injected ".`" is consumed by Dot()).
        let mut e = eng();
        assert_eq!(e.translate('k'), format!("{B_K}"));
        assert_eq!(e.translate('|'), format!("{B_K}."));
        // Leading: "|k" -> .ক.
        let mut e = eng();
        assert_eq!(e.translate('|'), ".");
        assert_eq!(e.translate('k'), format!(".{B_K}"));
    }

    #[test]
    fn pipe_to_dot_disabled_passes_pipe_through() {
        let mut e = eng();
        e.options.pipe_to_dot = false;
        assert_eq!(e.translate('|'), "|");
    }

    #[test]
    fn numpad_decimal_feeds_the_dot_backtick_sequence_like_classic() {
        // Classic's VK_DECIMAL branch is `AddStr('.`')` (clsE2BCharBased.pas
        // :493-495), which Dot() collapses to a literal PERIOD — the SAME
        // two-char route the PipeToDot `|` key takes (:569-576), and unlike
        // the OEM '.' key, whose lone '.' gives a dāri. The TSF layer routes
        // VK_DECIMAL through `translate_seq(".`")`; this pins the engine side
        // of that route (audit #118, finding F-1).
        let mut e = eng();
        assert_eq!(e.translate_seq(".`"), ".");
        // Mid-word, mirroring the pipe test above: "k" + numpad decimal.
        let mut e = eng();
        assert_eq!(e.translate('k'), format!("{B_K}"));
        assert_eq!(e.translate_seq(".`"), format!("{B_K}."));
        // The OEM '.' key still gives a dāri — only the numpad route changed.
        let mut e = eng();
        assert_eq!(e.translate('.'), B_DARI.to_string());
        // And the route is identical to what PipeToDot produces.
        let mut via_pipe = eng();
        let mut via_numpad = eng();
        assert_eq!(via_pipe.translate('|'), via_numpad.translate_seq(".`"));
    }

    #[test]
    fn success_criterion_phrase_converts() {
        // The port's success criterion — faithful romanization: smallO maps
        // word-initial lowercase o→অ and O→ও; "abdul" (not "obdul") gives আব্দুল.
        let mut e = eng();
        let mut composed = String::new();
        let mut last = String::new();
        for ch in "ami O abdul korim".chars() {
            if ch == ' ' {
                composed.push_str(&last);
                e.reset();
                composed.push(' ');
                last = String::new();
                continue;
            }
            last = e.translate(ch);
        }
        composed.push_str(&last);
        assert_eq!(composed, "আমি ও আব্দুল করিম");
    }

    #[test]
    fn cut_text_splits_ignorables_with_colon_asymmetry() {
        // (s_ignore, mid, e_ignore). The leading/trailing ignorable set and
        // the ':' asymmetry mirror clsE2BCharBased.pas:243-289.
        let cases: &[(&str, &str, &str, &str)] = &[
            ("ami", "", "ami", ""),
            (".ami.", ".", "ami", "."),
            ("!!ka??", "!!", "ka", "??"),
            ("ami:", "", "ami", ":"),   // trailing ':' IS ignorable
            (":ami", "", ":ami", ""),   // leading ':' BREAKS the scan
            ("a:b", "", "a:b", ""),     // interior ':' untouched
            ("`ami`", "`", "ami", "`"), // backtick ignorable both sides
            ("", "", "", ""),
            ("...", "...", "", ""), // all-ignorable: whole string is prefix
        ];
        for (input, s, m, e) in cases {
            assert_eq!(
                cut_text(input),
                (s.to_string(), m.to_string(), e.to_string()),
                "{input:?}"
            );
        }
    }

    #[test]
    fn cut_text_lanes_divergence_is_pinned() {
        // #104 ruling (2026-11-18): record the CURRENT divergence between the
        // two CutText ports. This is an oracle for a future, gated unification
        // (only with a Delphi proof), not a behavior change to either lane.
        // Row: (input, autocorrect-lane (s,m,e), dict-lane (s,m,e)).
        type Seg = (&'static str, &'static str, &'static str);
        let dict = crate::parser::PhoneticParser::avro();
        let cases: &[(&str, Seg, Seg)] = &[
            // Control rows — both lanes agree.
            ("ami", ("", "ami", ""), ("", "ami", "")),
            (".ami.", (".", "ami", "."), (".", "ami", ".")),
            // Trailing ':': autocorrect lane ignores it; dict lane keeps it
            // in the main word (colon ignorable only after a backtick).
            ("ami:", ("", "ami", ":"), ("", "ami:", "")),
            // Backtick wrapping: autocorrect lane ignores it on both sides;
            // dict lane ignores it only next to ':' or '.'.
            ("`ami`", ("`", "ami", "`"), ("", "`ami`", "")),
            // Double comma is a deliberate boundary in the dict lane but not
            // in the autocorrect lane — on both the leading and trailing side.
            (",,ami", (",,", "ami", ""), ("", ",,ami", "")),
            ("ami,,", ("", "ami", ",,"), ("", "ami,,", "")),
            // Leading ':'+backtick: dict lane strips it; autocorrect lane's
            // leading scan breaks on the ':'.
            (":`ami", ("", ":`ami", ""), (":`", "ami", "")),
        ];
        for (input, ac, dc) in cases {
            assert_eq!(
                cut_text(input),
                (ac.0.to_string(), ac.1.to_string(), ac.2.to_string()),
                "autocorrect lane, {input:?}"
            );
            assert_eq!(
                dict.cut_text(input),
                (dc.0.to_string(), dc.1.to_string(), dc.2.to_string()),
                "dict lane, {input:?}"
            );
        }
    }

    #[test]
    fn suffix_splice_matches_delphi_rules() {
        use crate::bangla::{B_AAKAR, B_EKAR, B_R};
        // Expected strings are built from constants — a typed য় literal can
        // carry the decomposed form and silently mismatch (§bangla-nfc).
        // Vowel (incl. kar!) final + kar-initial suffix → য় inserted.
        assert_eq!(splice_suffix("ভাই", "ের"), format!("ভাই{B_Y}ের"));
        assert_eq!(
            splice_suffix(&format!("ক{B_AAKAR}"), &format!("{B_EKAR}{B_R}")),
            format!("ক{B_AAKAR}{B_Y}{B_EKAR}{B_R}")
        );
        // ৎ final → stripped, ত spliced in.
        assert_eq!(splice_suffix("উৎ", "ের"), "উতের");
        // ং final → stripped, ঙ spliced in.
        assert_eq!(
            splice_suffix(&format!("গা{}", crate::bangla::B_ANUSHAR), "ের"),
            format!("গা{B_NGA}{B_EKAR}{B_R}")
        );
        // Consonant final or non-kar suffix → plain concatenation.
        assert_eq!(splice_suffix("কার", "ের"), "কারের");
        assert_eq!(splice_suffix("ভাই", "র"), "ভাইর");
    }

    #[test]
    fn abbreviation_all_caps_expands() {
        assert_eq!(abbreviation_convert("ABC").as_deref(), Some("এবিসি"));
        assert_eq!(abbreviation_convert("X").as_deref(), Some("এক্স"));
        // W → ডব্লিউ (ড ব ্ ল ি উ), from the clsAbbreviation table.
        let w: String = [
            crate::bangla::B_DD,
            crate::bangla::B_B,
            crate::bangla::B_HASANTA,
            crate::bangla::B_L,
            B_IKAR,
            crate::bangla::B_U,
        ]
        .iter()
        .collect();
        assert_eq!(abbreviation_convert("W").as_deref(), Some(w.as_str()));
        // Lowercase / mixed → not an abbreviation.
        assert_eq!(abbreviation_convert("abc"), None);
        assert_eq!(abbreviation_convert("Abc"), None);
        // Digits pass the ALL-CAPS gate (uppercase no-op) and map to Bangla.
        assert_eq!(
            abbreviation_convert("0123456789").as_deref(),
            Some("০১২৩৪৫৬৭৮৯")
        );
    }

    #[test]
    fn dict_mode_selects_dictionary_word_over_char_conversion() {
        // Real-DB fact: the "abdul" regex matches both আবদুল and আব্দুল; the
        // char conversion is আব্দুল. Seeded with ONLY আবদুল, DICT must commit
        // the dictionary word, CHAR the char conversion.
        let mut dict = Engine::new(EngineOptions {
            phonetic_mode: PhoneticMode::Dict,
            ..Default::default()
        });
        dict.attach_db(temp_db(&[("A", &["আবদুল"])], &[]));
        assert_eq!(type_word(&mut dict, "abdul").as_str(), "আবদুল");

        let mut char_mode = Engine::new(EngineOptions::default()); // Char
        char_mode.attach_db(temp_db(&[("A", &["আবদুল"])], &[]));
        assert_eq!(type_word(&mut char_mode, "abdul").as_str(), "আব্দুল");

        // The preview list holds T1, the dictionary item, then raw English.
        assert_eq!(char_mode.last_candidates()[0], "আব্দুল");
        assert!(char_mode.last_candidates().contains(&"আবদুল".to_string()));
        assert_eq!(char_mode.last_candidates().last().unwrap(), "abdul");
    }

    struct TestLm {
        uni: Vec<(&'static str, u32)>,
        bi: Vec<(&'static str, &'static str, u32)>,
    }
    impl LanguageModel for TestLm {
        fn unigram(&self, w: &str) -> u32 {
            self.uni
                .iter()
                .find(|(k, _)| *k == w)
                .map_or(0, |(_, v)| *v)
        }
        fn bigram(&self, p: &str, w: &str) -> u32 {
            self.bi
                .iter()
                .find(|(a, k, _)| *a == p && *k == w)
                .map_or(0, |(_, _, v)| *v)
        }
        fn successors(&self, _ctx: &[&str], _k: usize) -> Vec<String> {
            Vec::new()
        }
    }

    #[test]
    fn smartrank_off_keeps_classic_order() {
        // The switch is default-off: classic similar_sort order wins and the
        // goldens stay byte-identical (the whole existing suite proves it).
        let mut e = Engine::new(EngineOptions {
            phonetic_mode: PhoneticMode::Dict,
            ..Default::default()
        });
        e.attach_db(temp_db(&[("B", &["বাক", "বাঁক"])], &[]));
        assert_eq!(type_word(&mut e, "bak"), format!("{B_B}{B_AAKAR}{B_K}"));
    }

    #[test]
    fn smartrank_reorders_by_corpus_weight_when_on() {
        use crate::bangla::{B_AAKAR, B_B, B_CHANDRA, B_K};
        let mut e = Engine::new(EngineOptions {
            phonetic_mode: PhoneticMode::Dict,
            smart_rank: true,
            ..Default::default()
        });
        e.attach_db(temp_db(&[("B", &["বাক", "বাঁক"])], &[]));
        // Corpus says বাঁক is the common word: SmartRank orders the WHOLE
        // Bengali list by LM weight (#25), so বাঁক leads and row 0 is the
        // default selection. Raw English stays last.
        e.attach_lm(std::sync::Arc::new(TestLm {
            uni: vec![("বাঁক", 999), ("বাক", 1)],
            bi: Vec::new(),
        }));
        assert_eq!(
            type_word(&mut e, "bak"),
            format!("{B_B}{B_AAKAR}{B_CHANDRA}{B_K}")
        );
        let cands = e.last_candidates();
        assert_eq!(cands[0], format!("{B_B}{B_AAKAR}{B_CHANDRA}{B_K}"));
        assert_eq!(cands[1], format!("{B_B}{B_AAKAR}{B_K}"));
        assert_eq!(cands.last().unwrap(), "bak");
        assert_eq!(e.selected_index(), Some(0));
    }

    /// #25 settings matrix: phonetic_mode × smart_rank × LM × DB. Exact
    /// list and default selection per combination over one synthetic DB
    /// (real-DB ekta/ami/tumi expectations: tests/lm_candidate_order.rs).
    #[test]
    fn smartrank_settings_matrix_orders_only_with_lm_and_leaves_classic_intact() {
        use crate::bangla::{B_AAKAR, B_B, B_CHANDRA, B_K};
        let bak = format!("{B_B}{B_AAKAR}{B_K}");
        let bnak = format!("{B_B}{B_AAKAR}{B_CHANDRA}{B_K}");
        for mode in [
            PhoneticMode::Dict,
            PhoneticMode::Char,
            PhoneticMode::OnlyChar,
        ] {
            for smart in [false, true] {
                for lm in [false, true] {
                    for db in [false, true] {
                        let mut e = Engine::new(EngineOptions {
                            phonetic_mode: mode,
                            smart_rank: smart,
                            ..Default::default()
                        });
                        if db {
                            e.attach_db(temp_db(&[("B", &["বাক", "বাঁক"])], &[]));
                        }
                        if lm {
                            e.attach_lm(std::sync::Arc::new(TestLm {
                                uni: vec![("বাঁক", 999), ("বাক", 1)],
                                bi: Vec::new(),
                            }));
                        }
                        type_word(&mut e, "bak");
                        let got = (e.last_candidates().to_vec(), e.selected_index());
                        // Ranking engages only with smart_rank ON + LM + DB +
                        // a multi-letter word (OnlyChar short-circuits like
                        // no-DB). No autocorrect dict here → T1 == T2.
                        let ranked = smart && lm && db && mode != PhoneticMode::OnlyChar;
                        let expect: (Vec<String>, Option<usize>) =
                            if !db || mode == PhoneticMode::OnlyChar {
                                // Early return: [T1] only (T2 == T1, no English row).
                                (vec![bak.clone()], Some(0))
                            } else if ranked {
                                // Whole Bengali list LM-ordered; row 0 selected.
                                (vec![bnak.clone(), bak.clone(), "bak".to_string()], Some(0))
                            } else {
                                // Classic list + precedence. Here w[0] = T1 for
                                // DICT and T2 = T1 for CHAR, so both select row 0.
                                (vec![bak.clone(), bnak.clone(), "bak".to_string()], Some(0))
                            };
                        assert_eq!(got, expect, "mode={mode:?} smart={smart} lm={lm} db={db}");
                    }
                }
            }
        }
    }

    #[test]
    fn smartrank_context_boost_from_committed_history() {
        use crate::bangla::{B_AAKAR, B_B, B_CHANDRA, B_K};
        let mut e = Engine::new(EngineOptions {
            phonetic_mode: PhoneticMode::Dict,
            smart_rank: true,
            ..Default::default()
        });
        e.attach_db(temp_db(&[("B", &["বাক", "বাঁক"])], &[]));
        // Equal unigram counts; a bigram from the last committed word lifts
        // বাল over বাক. (তার as a literal is an LM KEY and commit string only
        // — compared against itself, so the NFC rule does not bite.)
        e.attach_lm(std::sync::Arc::new(TestLm {
            uni: vec![("বাক", 5), ("বাঁক", 5)],
            bi: vec![("তার", "বাঁক", 50)],
        }));
        e.commit(Some("তার"));
        assert_eq!(
            type_word(&mut e, "bak"),
            format!("{B_B}{B_AAKAR}{B_CHANDRA}{B_K}")
        );
        // reset() clears the context: the unigram tie falls back to classic
        // similar_sort order (বাক, LD 0 vs T2).
        e.reset();
        assert_eq!(type_word(&mut e, "bak"), format!("{B_B}{B_AAKAR}{B_K}"));
    }

    #[test]
    fn dict_mode_golden_ami() {
        // The flagship case: "ami" → আমি from the dictionary (real-DB fact:
        // the only regex match for "ami").
        let mut e = Engine::new(EngineOptions {
            phonetic_mode: PhoneticMode::Dict,
            ..Default::default()
        });
        e.attach_db(temp_db(&[("A", &["আমি"])], &[]));
        assert_eq!(e.translate('a').as_str(), "আ");
        assert_eq!(e.translate('m').as_str(), "আম");
        assert_eq!(e.translate('i').as_str(), "আমি");
    }

    #[test]
    fn single_letter_selects_char_even_in_dict_mode() {
        // ParseAndSend :1242: len(Middle_Main_T) = 1 → SelectFirstItem = T1,
        // even when the dictionary has candidates ("k" → [ক]).
        let mut e = Engine::new(EngineOptions {
            phonetic_mode: PhoneticMode::Dict,
            ..Default::default()
        });
        e.attach_db(temp_db(&[("K", &["ক"])], &[]));
        assert_eq!(e.translate('k').as_str(), "ক");
    }

    #[test]
    fn no_dictionary_match_selects_char_conversion() {
        let mut e = Engine::new(EngineOptions {
            phonetic_mode: PhoneticMode::Dict,
            ..Default::default()
        });
        e.attach_db(temp_db(&[("K", &["ক"])], &[]));
        // "kt" — no match in the seeded K bucket → T1 (char conversion ক্ত).
        assert_eq!(type_word(&mut e, "kt").as_str(), "ক্ত");
    }

    #[test]
    fn autocorrect_beats_dictionary_when_conversions_differ() {
        // ParseAndSend :1246-1249: T1 ≠ T2 and FAutoCorrect → SelectItem(T1).
        // Autocorrect maps "ami" to something the dictionary would never pick.
        let mut e = Engine::new(EngineOptions {
            phonetic_mode: PhoneticMode::Dict,
            ..Default::default()
        });
        e.with_autocorrect(Autocorrect::parse("ami আমারা\n"));
        e.attach_db(temp_db(&[("A", &["আমি"])], &[]));
        assert_eq!(type_word(&mut e, "ami").as_str(), "আমারা");
        // Same setup with autocorrect OFF selects the dictionary word.
        let mut e2 = Engine::new(EngineOptions {
            phonetic_mode: PhoneticMode::Dict,
            autocorrect: false,
            ..Default::default()
        });
        e2.with_autocorrect(Autocorrect::parse("ami আমারা\n"));
        e2.attach_db(temp_db(&[("A", &["আমি"])], &[]));
        assert_eq!(type_word(&mut e2, "ami").as_str(), "আমি");
    }

    #[test]
    fn suffix_candidate_from_cached_stem_without_revalidation() {
        // Real-DB facts: "bhai" matches [বহাই, ভাই]; "bhaier" matches NOTHING
        // directly. The suffix splices onto the CACHED stem results — ভাই
        // (vowel-final) + kar-initial suffix gets য়; stems never revalidated.
        let mut e = Engine::new(EngineOptions {
            phonetic_mode: PhoneticMode::Dict,
            ..Default::default()
        });
        e.attach_db(temp_db(&[("B", &["বহাই", "ভাই"])], &[("er", "ের")]));
        assert_eq!(type_word(&mut e, "bhai").as_str(), "ভাই");
        // Stem is now cached at slot 4.
        let (_, stem) = e.phonetic_cache[4].as_ref().unwrap();
        assert_eq!(stem, &vec!["বহাই".to_string(), "ভাই".to_string()]);
        // Continue typing the suffix — direct search is empty, but AddSuffix
        // produces both splices; SimilarSort (LD to T2=ভাইএর) puts ভাইয়ের
        // (closer) first, so DICT selects it.
        let selected = type_word(&mut e, "er");
        assert_eq!(selected.as_str(), format!("ভাই{B_Y}ের"));
        assert!(e.last_candidates().contains(&format!("বহাই{B_Y}ের")));
    }

    #[test]
    fn add_suffix_sorts_and_dedups_even_for_a_one_char_middle() {
        // Classic sets the list flags BEFORE the length guard
        // (clsE2BCharBased.pas:133-136): `rList.Sorted := True;
        // Duplicates := dupIgnore;` run for EVERY middle, then `if iLen >= 2`
        // only gates the splice loop. So even a 1-char word must end sorted
        // and deduplicated. The early return dropped that — audit #118, F-3.
        let e = eng();
        let mut rows = vec!["Z".to_string(), "A".to_string(), "A".to_string()];
        e.add_suffix("a", &mut rows);
        assert_eq!(rows, vec!["A".to_string(), "Z".to_string()]);
    }

    #[test]
    fn add_suffix_expanding_lowercase_cannot_underflow_stem_len() {
        // 'İ' (U+0130) lowercases to TWO chars ("i" + combining dot above).
        // A Suffix row equal to that expanded tail is therefore LONGER than
        // the tail it came from: `ilen - is_suffix.chars().count()` underflowed
        // (debug panic) and indexed phonetic_cache out of bounds (release).
        let mut e = Engine::new(EngineOptions::default());
        let expanded = "İİ".to_lowercase();
        e.attach_db(temp_db(&[("A", &["আমি"])], &[(expanded.as_str(), "ের")]));
        let mut rows = Vec::new();
        e.add_suffix("aİİ", &mut rows);
        // No panic; the stem slot is empty so nothing splices.
        assert!(rows.is_empty());
    }

    #[test]
    fn phonetic_cache_survives_backspace_and_clears_on_reset() {
        let mut e = Engine::new(EngineOptions {
            phonetic_mode: PhoneticMode::Dict,
            ..Default::default()
        });
        e.attach_db(temp_db(&[("A", &["আমি"])], &[]));
        type_word(&mut e, "ami");
        assert!(e.phonetic_cache[3].is_some());
        e.backspace(); // "am"
        assert!(e.phonetic_cache[3].is_some(), "backspace keeps the cache");
        e.reset();
        assert!(e.phonetic_cache.iter().all(|s| s.is_none()));
    }

    #[test]
    fn pad_results_wraps_candidates_in_converted_affixes() {
        // CutText splits ".ami." → (".", "ami", "."); PadResults converts the
        // affixes with the PARSER ('.' → ।), so candidates arrive ।+word+।.
        let mut e = Engine::new(EngineOptions {
            phonetic_mode: PhoneticMode::Dict,
            ..Default::default()
        });
        e.attach_db(temp_db(&[("A", &["আমি"])], &[]));
        type_word(&mut e, ".ami.");
        let expected = format!("{B_DARI}আমি{B_DARI}");
        assert!(
            e.last_candidates().contains(&expected),
            "candidates: {:?}",
            e.last_candidates()
        );
    }

    #[test]
    fn onlychar_mode_never_touches_the_dictionary() {
        let mut e = Engine::new(EngineOptions {
            phonetic_mode: PhoneticMode::OnlyChar,
            ..Default::default()
        });
        e.attach_db(temp_db(&[("A", &["আমি"])], &[]));
        assert_eq!(type_word(&mut e, "ami").as_str(), "আমি");
        // No dictionary item in the preview list — only T1 (+T2) and English.
        assert!(!e.last_candidates().iter().any(|c| c != "আমি" && c != "ami"));
    }

    #[test]
    fn longer_than_max_english_length_skips_dictionary() {
        let mut e = Engine::new(EngineOptions {
            phonetic_mode: PhoneticMode::Dict,
            ..Default::default()
        });
        e.attach_db(temp_db(&[("A", &["আমি"])], &[]));
        let long = "a".repeat(MAX_ENGLISH_LENGTH + 1);
        let selected = type_word(&mut e, &long);
        // Falls back to the char conversion of the whole buffer (T1).
        assert_eq!(selected, e.convert(&long));
    }

    // ---- exhaustive selection + suffix + cache ---------------------------

    /// The full ParseAndSend selection truth table (:1234-1283), one engine
    /// per cell. আমী is a real "ami"-regex dictionary match that differs from
    /// the char conversion আমি; the autocorrect entry makes T1 ≠ T2 possible.
    #[test]
    fn selection_truth_table_matches_parse_and_send() {
        use crate::bangla::B_IIKAR;
        let amii = format!("{B_AA}{B_M}{B_IIKAR}"); // আমী (dict word for "ami")
        let char_ami = "আমি".to_string(); // T1 == T2 without autocorrect
        let corrected = "আমারা".to_string(); // T1 with the autocorrect entry

        fn cell(mode: PhoneticMode, autocorrect: bool, entry: bool, db: bool) -> String {
            let mut e = Engine::new(EngineOptions {
                phonetic_mode: mode,
                autocorrect,
                ..Default::default()
            });
            if entry {
                e.with_autocorrect(Autocorrect::parse("ami আমারা\n"));
            }
            if db {
                e.attach_db(temp_db(&[("A", &["আমী"])], &[]));
            }
            type_word(&mut e, "ami")
        }

        // DICT: dictionary-first unless autocorrect changed the conversion.
        assert_eq!(cell(PhoneticMode::Dict, true, false, true), amii); // T1==T2 → w[0]
        assert_eq!(cell(PhoneticMode::Dict, true, true, true), corrected); // ac beats dict
        assert_eq!(cell(PhoneticMode::Dict, false, true, true), amii); // ac off → w[0]
        assert_eq!(cell(PhoneticMode::Dict, true, true, false), corrected); // no db → T1
                                                                            // CHAR: T2 normally — but FAutoCorrect selects T1 in BOTH modes when
                                                                            // the conversions differ (clsE2BCharBased.pas:1246-1249: the mode
                                                                            // split only exists in the FAutoCorrect=false branch).
        assert_eq!(cell(PhoneticMode::Char, true, false, true), char_ami);
        assert_eq!(cell(PhoneticMode::Char, true, true, true), corrected); // T1
        assert_eq!(cell(PhoneticMode::Char, false, true, true), char_ami); // T2
                                                                           // ONLYCHAR: dictionary never consulted.
        assert_eq!(cell(PhoneticMode::OnlyChar, true, true, true), corrected); // T1
        assert_eq!(cell(PhoneticMode::OnlyChar, false, true, true), char_ami); // T2
        assert_eq!(cell(PhoneticMode::OnlyChar, true, true, false), corrected);
    }

    /// The য়-insertion fires ONLY before kar-initial suffixes (IsKar on the
    /// suffix's first char). Full-vowel and consonant-initial suffixes splice
    /// plainly even onto vowel-final stems (clsE2BCharBased.pas:149-162).
    #[test]
    fn suffix_y_insertion_only_before_kar_initial_suffixes() {
        // Suffix table mix: 'er'→ের (kar), 'o'→ও (full vowel), 'r'→র (consonant).
        let mut e = Engine::new(EngineOptions {
            phonetic_mode: PhoneticMode::Dict,
            ..Default::default()
        });
        e.attach_db(temp_db(
            &[("B", &["ভাই"])],
            &[("er", "ের"), ("o", "ও"), ("r", "র")],
        ));
        // kar-initial: ভাই + য় + ের
        assert_eq!(type_word(&mut e, "bhaier").as_str(), format!("ভাই{B_Y}ের"));
        e.reset();
        // full-vowel-initial: plain ভাইও (NO য়)
        assert_eq!(type_word(&mut e, "bhaio").as_str(), "ভাইও");
        e.reset();
        // consonant-initial: plain ভাইর
        assert_eq!(type_word(&mut e, "bhair").as_str(), "ভাইর");
    }

    /// PhoneticCache slot semantics: slots key by length, OVERWRITTEN by the
    /// last search of that length; the hit path (backspace then retype)
    /// reuses stored results (AddToCache :181-189, hit check :1194).
    #[test]
    fn phonetic_cache_slots_overwrite_and_hits_reuse() {
        let mut e = Engine::new(EngineOptions {
            phonetic_mode: PhoneticMode::Dict,
            ..Default::default()
        });
        e.attach_db(temp_db(&[("K", &["ক"]), ("B", &["ব"])], &[]));
        type_word(&mut e, "ka"); // slot 2 = "ka"
        assert_eq!(e.phonetic_cache[2].as_ref().unwrap().0, "ka");
        e.reset();
        type_word(&mut e, "ba"); // slot 2 overwritten by "ba"
        assert_eq!(e.phonetic_cache[2].as_ref().unwrap().0, "ba");
        e.reset();

        // Hit path: type "kar", backspace to "ka", retype "r" — the final
        // compose takes the cache-hit branch (slot 3 still "kar").
        let first = type_word(&mut e, "kar");
        e.backspace(); // "ka"
        let again = type_word(&mut e, "r"); // "kar" again — slot-3 hit
        assert_eq!(first, again);
        assert_eq!(e.phonetic_cache[3].as_ref().unwrap().0, "kar");
    }

    /// The complete clsAbbreviation.pas table (:54-90) — every letter and
    /// digit, built from bangla.rs constants.
    #[test]
    fn abbreviation_table_complete() {
        use crate::bangla::{
            B_AAKAR, B_B, B_BH, B_C, B_DD, B_E, B_HASANTA, B_I, B_J, B_K, B_L, B_M, B_N, B_O, B_P,
            B_PH, B_R, B_S, B_TT, B_U,
        };
        let ekar = B_EKAR;
        let expected: Vec<(char, String)> = vec![
            ('A', format!("{B_E}")),
            ('B', format!("{B_B}{B_IKAR}")),
            ('C', format!("{B_S}{B_IKAR}")),
            ('D', format!("{B_DD}{B_IKAR}")),
            ('E', format!("{B_I}")),
            ('F', format!("{B_E}{B_PH}")),
            ('G', format!("{B_J}{B_IKAR}")),
            ('H', format!("{B_E}{B_I}{B_C}")),
            ('I', format!("{B_AA}{B_I}")),
            ('J', format!("{B_J}{ekar}")),
            ('K', format!("{B_K}{ekar}")),
            ('L', format!("{B_E}{B_L}")),
            ('M', format!("{B_E}{B_M}")),
            ('N', format!("{B_E}{B_N}")),
            ('O', format!("{B_O}")),
            ('P', format!("{B_P}{B_IKAR}")),
            ('Q', format!("{B_K}{B_IKAR}{B_U}")),
            ('R', format!("{B_AA}{B_R}")),
            ('S', format!("{B_E}{B_S}")),
            ('T', format!("{B_TT}{B_IKAR}")),
            ('U', format!("{B_I}{B_U}")),
            ('V', format!("{B_BH}{B_IKAR}")),
            ('W', format!("{B_DD}{B_B}{B_HASANTA}{B_L}{B_IKAR}{B_U}")),
            ('X', format!("{B_E}{B_K}{B_HASANTA}{B_S}")),
            ('Y', format!("{B_O}{B_Y}{B_AAKAR}{B_I}")),
            ('Z', format!("{B_J}{ekar}{B_DD}")),
            ('0', format!("{B_0}")),
            ('1', format!("{B_1}")),
            ('2', format!("{B_2}")),
            ('3', format!("{B_3}")),
            ('4', format!("{B_4}")),
            ('5', format!("{B_5}")),
            ('6', format!("{B_6}")),
            ('7', format!("{B_7}")),
            ('8', format!("{B_8}")),
            ('9', format!("{B_9}")),
        ];
        for (input, want) in &expected {
            assert_eq!(
                abbreviation_convert(&input.to_string()),
                Some(want.clone()),
                "letter {input}"
            );
        }
        // The whole alphabet at once round-trips through the same table.
        let all: String = expected.iter().map(|(c, _)| *c).collect();
        let joined: String = expected.iter().map(|(_, w)| w.clone()).collect();
        assert_eq!(abbreviation_convert(&all), Some(joined));
    }

    /// The T5 navigation key claims mirror classic gating (:1052/:1068/:1107,
    /// :1419): UP/DOWN/TAB only while a selectable list exists (and TAB only
    /// with TabBrowsing), ESC while mid-word.
    #[test]
    fn key_gate_claims_candidate_navigation_while_selectable() {
        let mut e = Engine::new(EngineOptions {
            phonetic_mode: PhoneticMode::Dict,
            ..Default::default()
        });
        e.attach_db(temp_db(&[("B", &["বহাই", "ভাই"])], &[("er", "ের")]));
        // Fresh engine, not composing: nothing claimed.
        assert!(!e.is_key_needed(0x26, '\0', false)); // UP
        assert!(!e.is_key_needed(0x09, '\0', false)); // TAB
        assert!(!e.is_key_needed(0x1B, '\0', false)); // ESC
        type_word(&mut e, "bhaier");
        assert!(e.is_key_needed(0x26, '\0', true)); // UP
        assert!(e.is_key_needed(0x28, '\0', true)); // DOWN
        assert!(e.is_key_needed(0x09, '\0', true)); // TAB (TabBrowsing on)
        assert!(e.is_key_needed(0x1B, '\0', true)); // ESC mid-word
        assert!(!e.is_key_needed(0x25, '\0', true)); // LEFT still passes
        e.options.tab_browsing = false;
        assert!(!e.is_key_needed(0x09, '\0', true)); // TAB gated off
    }

    /// T5 step-1 semantics — CandidateDict override + manual selection.
    #[test]
    fn remembered_choice_wins_over_everything_and_falls_back_to_first() {
        // Probed list for "bhaier": [ভাইএর(T1), ভাইয়ের, বহাইয়ের, "bhaier"].
        // A remembered choice may even be the raw ENGLISH option (SelectItem
        // searches the whole list, :596-607); not-in-list → first item.
        let mut e = Engine::new(EngineOptions {
            phonetic_mode: PhoneticMode::Dict,
            ..Default::default()
        });
        e.attach_db(temp_db(&[("B", &["ভাই"])], &[("er", "ের")]));
        let mut dict = std::collections::HashMap::new();
        dict.insert("bhaier".to_string(), "bhaier".to_string()); // raw English!
        e.with_candidate_dict(dict);
        assert_eq!(type_word(&mut e, "bhaier").as_str(), "bhaier");

        let mut e2 = Engine::new(EngineOptions {
            phonetic_mode: PhoneticMode::Dict,
            ..Default::default()
        });
        e2.attach_db(temp_db(&[("B", &["ভাই"])], &[("er", "ের")]));
        let mut dict2 = std::collections::HashMap::new();
        dict2.insert("bhaier".to_string(), "অসম্ভব".to_string()); // not in list
        e2.with_candidate_dict(dict2);
        assert_eq!(type_word(&mut e2, "bhaier").as_str(), "ভাইএর"); // list[0]
    }

    /// A CandidateOptions.dat entry written by classic may be DECOMPOSED; the
    /// load boundary must canonicalize or the byte-equality find silently
    /// ignores the remembered choice (§bangla-nfc).
    #[test]
    fn candidate_dict_load_canonicalizes_decomposed_values() {
        let mut e = Engine::new(EngineOptions {
            phonetic_mode: PhoneticMode::Dict,
            ..Default::default()
        });
        e.attach_db(temp_db(&[("B", &["ভাই"])], &[("er", "ের")]));
        // Decompose the য় inside ভাইয়ের via the closure table (constant-
        // built, never typed literals).
        let mut decomposed = format!("ভাই{B_Y}ের");
        for (d, p) in crate::bangla::DECOMPOSED_SEQUENCES {
            decomposed = decomposed.replace(p, d);
        }
        assert_ne!(decomposed, format!("ভাই{B_Y}ের"), "must actually decompose");
        let mut dict = std::collections::HashMap::new();
        dict.insert("bhaier".to_string(), decomposed);
        e.with_candidate_dict(dict);
        // The decomposed entry must still win (canonicalized on load), not
        // fall back to list[0].
        assert_eq!(type_word(&mut e, "bhaier").as_str(), format!("ভাই{B_Y}ের"));
    }

    #[test]
    fn select_next_prev_wrap_and_remember() {
        let mut e = Engine::new(EngineOptions {
            phonetic_mode: PhoneticMode::Dict,
            ..Default::default()
        });
        // Both stems → list [ভাইএর(T1), ভাইয়ের, বহাইয়ের, "bhaier"].
        e.attach_db(temp_db(&[("B", &["বহাই", "ভাই"])], &[("er", "ের")]));
        assert_eq!(type_word(&mut e, "bhaier").as_str(), format!("ভাই{B_Y}ের"));
        assert!(e.is_selectable());
        assert_eq!(e.selected_index(), Some(1)); // ভাইয়ের (DICT default)

        // next → বহাইয়ের; again → "bhaier" (last); again → wraps to 0.
        assert_eq!(e.select_next().unwrap(), format!("বহাই{B_Y}ের"));
        assert_eq!(e.select_next().unwrap(), "bhaier");
        assert_eq!(e.select_next().unwrap(), "ভাইএর"); // wrap
                                                      // prev from 0 wraps to the last item.
        assert_eq!(e.select_prev().unwrap(), "bhaier");
        // Manual choice is remembered per the English mid (:1553-1565).
        assert_eq!(
            e.candidate_dict().get("bhaier").map(|s| s.as_str()),
            Some("bhaier")
        );
    }

    #[test]
    fn manual_selection_not_remembered_when_save_candidate_off() {
        let mut e = Engine::new(EngineOptions {
            phonetic_mode: PhoneticMode::Dict,
            save_candidate: false,
            ..Default::default()
        });
        e.attach_db(temp_db(&[("B", &["ভাই"])], &[("er", "ের")]));
        type_word(&mut e, "bhaier");
        e.select_next();
        assert!(e.candidate_dict().is_empty());
    }

    #[test]
    fn show_prev_window_off_routes_to_char_path() {
        // ShowPrevWindow='NO' behaves like ONLYCHAR (:1174-1185) even with
        // a DB attached and DICT mode selected.
        let mut e = Engine::new(EngineOptions {
            phonetic_mode: PhoneticMode::Dict,
            show_prev_window: false,
            ..Default::default()
        });
        e.attach_db(temp_db(&[("B", &["ভাই"])], &[("er", "ের")]));
        assert_eq!(type_word(&mut e, "bhaier").as_str(), "ভাইএর"); // T1 char
                                                                  // No dictionary items in the preview list — char path only.
        assert!(!e
            .last_candidates()
            .iter()
            .any(|c| c.contains(&format!("{B_Y}"))));
    }

    #[test]
    fn manual_flag_clears_on_next_compose() {
        let mut e = Engine::new(EngineOptions {
            phonetic_mode: PhoneticMode::Dict,
            ..Default::default()
        });
        e.attach_db(temp_db(&[("B", &["ভাই"])], &[("er", "ের")]));
        type_word(&mut e, "bhaier");
        e.select_next();
        assert!(e.manually_selected);
        // Any further keystroke re-parses (ParseAndSend) and clears the
        // manual flag (:1291) — the remembered dict entry still applies.
        e.translate('r'); // "bhaires" — new parse
        assert!(!e.manually_selected);
    }

    /// A Suffix-table value stored DECOMPOSED must surface precomposed in
    /// candidates (canonical closure at load; §bangla-nfc).
    #[test]
    fn decomposed_suffix_value_surfaces_precomposed() {
        use crate::bangla::{B_NUKTA, B_Z};
        let decomposed_yoa = format!("{B_Z}{B_NUKTA}"); // য় decomposed
        let mut e = Engine::new(EngineOptions {
            phonetic_mode: PhoneticMode::Dict,
            ..Default::default()
        });
        e.attach_db(temp_db(&[("B", &["ভাই"])], &[("r", &decomposed_yoa)]));
        // "bhair" → ভাই + suffix; the suffix value must arrive NFC-normalized.
        assert_eq!(type_word(&mut e, "bhair").as_str(), format!("ভাই{B_Y}"));
    }

    // ---- #36: bounded composition buffer --------------------------------

    /// #36: the composition buffer is hard-capped, so a paste-like burst
    /// cannot grow it without bound. Every keystroke past the cap is ignored
    /// (buffer untouched) and returns the current composition. Timing-free:
    /// bounded per-keystroke cost is pinned by the prefix-equality assertion,
    /// not by a clock.
    #[test]
    fn composition_buffer_is_capped_and_overflow_matches_the_capped_prefix() {
        let mut e = eng();
        let mut last = String::new();
        for _ in 0..(MAX_COMPOSITION_CHARS * 10) {
            last = e.translate('a');
        }
        assert_eq!(e.buffer().chars().count(), MAX_COMPOSITION_CHARS);

        // Ignored keystrokes leave the buffer untouched and repeat the
        // composition of the capped prefix.
        let before = e.buffer().to_string();
        let again = e.translate('a');
        assert_eq!(e.buffer(), before.as_str());
        assert_eq!(again, last);

        // The overflowing run's final result equals a fresh run of exactly
        // the cap.
        let mut capped = eng();
        let mut expected = String::new();
        for _ in 0..MAX_COMPOSITION_CHARS {
            expected = capped.translate('a');
        }
        assert_eq!(last, expected);
    }

    /// #36: `translate_seq` (multi-char pushes: PipeToDot `|`, numpad decimal)
    /// is all-or-nothing: a sequence that fits is appended whole, one that
    /// does not is dropped whole (no partial append, no reparse).
    #[test]
    fn translate_seq_is_all_or_nothing_at_the_limit() {
        // Mixed repeating pattern with multi-byte chars at the boundary: a
        // homogeneous repeat cannot tell the exact slice from any other, and
        // a byte-length count would stop short of 256 chars on the Bengali
        // and accented chars.
        let unit = "ka১é.";
        let pattern: String = unit.repeat(MAX_COMPOSITION_CHARS);
        let expected: String = pattern.chars().take(MAX_COMPOSITION_CHARS).collect();
        assert_eq!(expected.chars().count(), MAX_COMPOSITION_CHARS);

        let mut e = eng();
        let got = e.translate_seq(&expected);
        assert_eq!(e.buffer(), expected.as_str());

        // Same from a fresh engine fed exactly the fitting sequence.
        let mut capped = eng();
        let expected_result = capped.translate_seq(&expected);
        assert_eq!(got, expected_result);

        // A sequence that does not fit ENTIRELY is skipped whole, even with
        // an empty buffer: nothing is appended and no reparse happens.
        let mut fresh = eng();
        assert_eq!(fresh.translate_seq(&pattern), "");
        assert!(fresh.buffer().is_empty());

        // At the cap nothing changes; one char short of the cap a 2-char
        // sequence (the PipeToDot ".`") appends nothing rather than a lone
        // "." (a dāri instead of the intended period).
        let before = e.buffer().to_string();
        assert_eq!(e.translate_seq("k`"), got);
        assert_eq!(e.buffer(), before.as_str());

        e.backspace();
        assert_eq!(e.buffer().chars().count(), MAX_COMPOSITION_CHARS - 1);
        let last = e.current_composition();
        assert_eq!(e.translate('|'), last);
        assert_eq!(e.buffer().chars().count(), MAX_COMPOSITION_CHARS - 1);
    }

    /// #36: `current_composition()` must return exactly what the last
    /// `compose()` returned. In the no-db branch with autocorrect OFF and
    /// T1 != T2, compose() returns T2, so `selected_index` must point at T2
    /// (it used to be pinned to 0 = T1, flipping the preedit on the cap path).
    #[test]
    fn current_composition_matches_last_compose_without_db_or_autocorrect() {
        let mut e = Engine::new(EngineOptions {
            autocorrect: false,
            ..Default::default()
        });
        // No DB attached: the no-db branch. The autocorrect entry makes
        // T1 (ON) = আমারা differ from T2 (OFF) = আমি.
        e.with_autocorrect(Autocorrect::parse("ami আমারা\n"));
        let last = type_word(&mut e, "ami");
        assert_eq!(last, "আমি", "autocorrect OFF selects T2");
        assert_ne!(
            e.last_candidates()[0],
            e.last_candidates()[1],
            "T1 != T2 in this branch"
        );
        // The preedit must stay T2, not flip back to T1.
        assert_eq!(e.current_composition(), last);
        assert_eq!(e.selected_index(), Some(1));

        // And through the cap path: an ignored keystroke repeats the last
        // compose() result instead of returning "".
        for _ in 0..(MAX_COMPOSITION_CHARS * 2) {
            e.translate('k');
        }
        assert_eq!(e.buffer().chars().count(), MAX_COMPOSITION_CHARS);
        let last = e.translate('k');
        assert_eq!(e.translate('k'), last);
        assert!(!last.is_empty());
    }

    /// #36: the cap never blocks Backspace — it always shrinks the buffer and
    /// frees room for new keystrokes.
    #[test]
    fn backspace_still_shrinks_a_capped_buffer() {
        let mut e = eng();
        for _ in 0..(MAX_COMPOSITION_CHARS + 5) {
            e.translate('a');
        }
        assert_eq!(e.buffer().chars().count(), MAX_COMPOSITION_CHARS);

        e.backspace();
        assert_eq!(e.buffer().chars().count(), MAX_COMPOSITION_CHARS - 1);

        // Room again: one keystroke refills the buffer to the cap.
        e.translate('a');
        assert_eq!(e.buffer().chars().count(), MAX_COMPOSITION_CHARS);

        // And backspacing the whole buffer still empties it.
        for _ in 0..MAX_COMPOSITION_CHARS {
            e.backspace();
        }
        assert!(e.buffer().is_empty());
    }
}

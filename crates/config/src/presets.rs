//! Typing presets on classic's own PhoneticMode axis: one field moved per
//! preset, so every preset is expressible in classic Avro too. "Dictionary
//! default" is the fresh-install default. Presets touch only the 8 live
//! phonetic/suggestion fields, never the fixed-layout flags or LatinPreedit.

use avro_keyboard_parser::{EngineOptions, PhoneticMode};

/// The typing presets shown as pills above the Typing cards.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    /// Classic out-of-box: character-default suggestions (CHAR).
    Classic,
    /// Our fresh-install default: dictionary-first suggestions (DICT).
    DictFirst,
    /// Char-only typing with the suggestion window off.
    Typewriter,
}

pub const ALL: [Preset; 3] = [Preset::Classic, Preset::DictFirst, Preset::Typewriter];

impl Preset {
    /// Pill label in the requested UI language.
    pub fn label(self, lang: crate::lang::Lang) -> &'static str {
        use crate::lang::Lang;
        match (self, lang) {
            (Preset::Classic, _) => "Classic Avro",
            (Preset::DictFirst, Lang::En) => "Dictionary default",
            (Preset::DictFirst, Lang::Bn) => "অভিধান-প্রথম",
            (Preset::Typewriter, Lang::En) => "Typewriter",
            (Preset::Typewriter, Lang::Bn) => "টাইপরাইটার",
        }
    }

    /// Status-line text shown after applying the preset (mockup toasts).
    pub fn describe(self, lang: crate::lang::Lang) -> &'static str {
        use crate::lang::Lang;
        match (self, lang) {
            (Preset::Classic, Lang::En) => "Classic Avro. Character-default suggestions.",
            (Preset::Classic, Lang::Bn) => "ক্লাসিক Avro — অক্ষর-প্রথম সাজেশন, ক্লাসিক Avro-র ডিফল্ট অবস্থা।",
            (Preset::DictFirst, Lang::En) => "Dictionary-default suggestions.",
            (Preset::DictFirst, Lang::Bn) => "অভিধান-প্রথম সাজেশন — ফ্রেশ-ইনস্টল ডিফল্ট।",
            (Preset::Typewriter, Lang::En) => "Typewriter. Char-only. No suggestion window.",
            (Preset::Typewriter, Lang::Bn) => {
                "টাইপরাইটার — char-only, সাজেশন উইন্ডো বন্ধ (ক্লাসিকেও এর সাথে \
                 সাজেশন অপশনগুলো নিষ্ক্রিয় হয়)।"
            }
        }
    }
}

/// Overwrite the 8 live phonetic/suggestion fields with the preset's values.
/// Fixed-layout flags are left untouched by construction (they are not read).
pub fn apply(opts: &mut EngineOptions, preset: Preset) {
    // Base shared by all three presets: classic's uRegistrySettings.pas
    // defaults for the non-mode fields.
    opts.autocorrect = true;
    opts.enable_jo_nukta = false; // Avro default: Shift+J yields plain জ
    opts.pipe_to_dot = true; // Avro default: | yields a plain period
    opts.follow_caret = true; // FollowCaretByDefault 'Yes'
    opts.show_prev_window = true; // ShowPrevWindow 'Yes'
    opts.tab_browsing = true; // TabBrowsing 'YES'
    opts.save_candidate = true; // SaveCandidate 'YES'
    opts.phonetic_mode = PhoneticMode::Char;
    match preset {
        Preset::Classic => {}
        Preset::DictFirst => opts.phonetic_mode = PhoneticMode::Dict,
        Preset::Typewriter => {
            // Char-only: classic disables the suggestion surface with it
            // (engine.rs routes to the char-only path when the window is off).
            opts.phonetic_mode = PhoneticMode::OnlyChar;
            opts.show_prev_window = false;
            opts.tab_browsing = false;
            opts.save_candidate = false;
        }
    }
}

/// Which preset (if any) the options currently equal, compared over exactly
/// the 8 fields `apply` writes. `None` = Custom.
pub fn detect(opts: &EngineOptions) -> Option<Preset> {
    let suggestion_surface = |p: Preset| {
        let mut probe = fresh_probe();
        apply(&mut probe, p);
        probe
    };
    // Compare only the 8 live fields; the fixed-layout flags are inert and
    // must never make a matching preset read as Custom.
    let same = |a: &EngineOptions, b: &EngineOptions| {
        a.phonetic_mode == b.phonetic_mode
            && a.autocorrect == b.autocorrect
            && a.enable_jo_nukta == b.enable_jo_nukta
            && a.pipe_to_dot == b.pipe_to_dot
            && a.show_prev_window == b.show_prev_window
            && a.tab_browsing == b.tab_browsing
            && a.follow_caret == b.follow_caret
            && a.save_candidate == b.save_candidate
    };
    ALL.into_iter()
        .find(|&p| same(opts, &suggestion_surface(p)))
}

/// A fresh `EngineOptions::default()` — the base every probe applies a
/// preset over (only the 8 live fields are compared).
fn fresh_probe() -> EngineOptions {
    EngineOptions::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A struct with the 8 live fields set to deliberate non-default values
    /// (so a no-op `apply` cannot pass) and the fixed-layout flags at
    /// sentinel values `apply` must preserve.
    fn scrambled() -> EngineOptions {
        EngineOptions {
            vowel_formating: false,
            old_style_reph: true,
            automatically_fix_chandra: false,
            numpad_bangla: true,
            full_old_style_typing: true,
            enable_jo_nukta: true,
            pipe_to_dot: false,
            autocorrect: false,
            phonetic_mode: PhoneticMode::OnlyChar,
            show_prev_window: false,
            tab_browsing: false,
            follow_caret: false,
            save_candidate: false,
            smart_rank: true,              // sentinel: presets never touch SmartRank
            restore_saved_candidate: true, // sentinel: presets never touch RestoreSavedCandidate
            predict: true,                 // sentinel: presets never touch Predict
            fuzzy_match: true,             // sentinel: presets never touch FuzzyMatch
            word_completion: true,         // sentinel: presets never touch WordCompletion
            lm_bigram_weight: 9.0, // sentinel: β is SmartRank-scoped, apply() must preserve it
        }
    }

    /// Expected flag values for `assert_matches`; unset fields default false.
    #[derive(Default)]
    struct Expect {
        autocorrect: bool,
        jo_nukta: bool,
        pipe: bool,
        preview: bool,
        tab: bool,
        follow: bool,
        save: bool,
    }

    fn assert_matches(opts: &EngineOptions, mode: PhoneticMode, e: Expect) {
        assert_eq!(opts.phonetic_mode, mode);
        assert_eq!(opts.autocorrect, e.autocorrect);
        assert_eq!(opts.enable_jo_nukta, e.jo_nukta);
        assert_eq!(opts.pipe_to_dot, e.pipe);
        assert_eq!(opts.show_prev_window, e.preview);
        assert_eq!(opts.tab_browsing, e.tab);
        assert_eq!(opts.follow_caret, e.follow);
        assert_eq!(opts.save_candidate, e.save);
    }

    /// Classic = uRegistrySettings.pas defaults: CHAR + everything on except
    /// jo-nukta (mockup PRESETS.classic).
    #[test]
    fn classic_matches_avro_defaults_and_preserves_fixed_flags() {
        let mut opts = scrambled();
        apply(&mut opts, Preset::Classic);
        assert_matches(
            &opts,
            PhoneticMode::Char,
            Expect {
                autocorrect: true,
                pipe: true,
                preview: true,
                tab: true,
                follow: true,
                save: true,
                ..Default::default()
            },
        );
        // Fixed-layout flags are NOT the preset's business (disabled until F24).
        assert!(!opts.vowel_formating);
        assert!(opts.old_style_reph);
        assert!(!opts.automatically_fix_chandra);
        assert!(opts.numpad_bangla);
        assert!(opts.full_old_style_typing);
    }

    /// Dictionary default = classic except PhoneticMode DICT (mockup
    /// PRESETS.dicfirst; also our fresh-install registry default).
    #[test]
    fn dictfirst_differs_from_classic_only_in_mode() {
        let mut classic = scrambled();
        apply(&mut classic, Preset::Classic);
        let mut dicfirst = scrambled();
        apply(&mut dicfirst, Preset::DictFirst);
        assert_eq!(dicfirst.phonetic_mode, PhoneticMode::Dict);
        classic.phonetic_mode = dicfirst.phonetic_mode;
        assert_eq!(
            classic, dicfirst,
            "DictFirst must equal Classic in every other field"
        );
    }

    /// Typewriter = char-only with the suggestion surface off; follow-caret
    /// stays on (mockup PRESETS.typewriter).
    #[test]
    fn typewriter_is_char_only_without_suggestions() {
        let mut opts = scrambled();
        apply(&mut opts, Preset::Typewriter);
        assert_matches(
            &opts,
            PhoneticMode::OnlyChar,
            Expect {
                autocorrect: true,
                pipe: true,
                follow: true,
                ..Default::default()
            },
        );
    }

    #[test]
    fn detect_recognizes_each_applied_preset() {
        for preset in ALL {
            let mut opts = scrambled();
            apply(&mut opts, preset);
            assert_eq!(
                detect(&opts),
                Some(preset),
                "detect must round-trip {preset:?}"
            );
        }
    }

    /// Any deviation in one of the 8 fields = Custom. (LatinPreedit is not
    /// part of EngineOptions, so a preset can never touch it.)
    #[test]
    fn detect_none_when_any_live_field_deviates() {
        let mut opts = scrambled();
        apply(&mut opts, Preset::Classic);
        opts.tab_browsing = false;
        assert_eq!(detect(&opts), None);
        let mut opts = scrambled();
        apply(&mut opts, Preset::Typewriter);
        opts.pipe_to_dot = false;
        assert_eq!(detect(&opts), None);
    }

    /// A hand-built (non-`apply`) state must read Custom, and the presets
    /// must be pairwise distinct over the 8 live fields (a field forgotten
    /// by both must not collapse two pills into one).
    #[test]
    fn detect_rejects_handbuilt_custom_and_presets_stay_distinct() {
        let mut opts = scrambled();
        apply(&mut opts, Preset::Typewriter);
        opts.phonetic_mode = PhoneticMode::Dict; // no preset has this shape
        assert_eq!(detect(&opts), None);

        for (i, a) in ALL.into_iter().enumerate() {
            for b in ALL.into_iter().skip(i + 1) {
                let mut oa = scrambled();
                apply(&mut oa, a);
                let mut ob = scrambled();
                apply(&mut ob, b);
                assert_ne!(oa, ob, "{a:?} and {b:?} must stay distinct");
            }
        }
    }
}

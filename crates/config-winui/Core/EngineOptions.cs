namespace AvroKeyboardConfig.Core;

/// Mirror of avro_keyboard_parser::PhoneticMode.
public enum PhoneticMode
{
    Dict,
    Char,
    OnlyChar,
}

/// Mirror of avro_keyboard_parser::EngineOptions — only the registry-exposed
/// fields (lm_bigram_weight is not persisted).
public sealed class EngineOptions
{
    /// Independent copy: instant-apply mutates a clone and commits it only
    /// after the registry write succeeded (a failed save must not leave the
    /// in-memory options ahead of the persisted ones).
    public EngineOptions Clone() => (EngineOptions)MemberwiseClone();

    public bool EnableJoNukta { get; set; } = false;      // reg 'NO'
    public bool PipeToDot { get; set; } = true;           // reg 'YES'
    public bool Autocorrect { get; set; } = true;         // reg 'Yes'
    public PhoneticMode PhoneticMode { get; set; } = PhoneticMode.Dict; // OUR default DICT (divergence)
    public bool OldStyleReph { get; set; } = true;
    public bool VowelFormating { get; set; } = true;
    public bool AutomaticallyFixChandra { get; set; } = true;
    public bool NumpadBangla { get; set; } = true;
    public bool FullOldStyleTyping { get; set; } = false;
    public bool ShowPrevWindow { get; set; } = true;
    public bool TabBrowsing { get; set; } = true;
    public bool FollowCaret { get; set; } = true;
    public bool SaveCandidate { get; set; } = true;
    // Smart trio OFF by default (issue #6) — must mirror tsf settings.rs +
    // parser product_defaults() (the drift test owns the lockstep).
    public bool SmartRank { get; set; } = false;
    public bool RestoreSavedCandidate { get; set; } = true;
    public bool Predict { get; set; } = false;
    public bool FuzzyMatch { get; set; } = false;
    public bool WordCompletion { get; set; } = false;
}

/// Mirror of crates/config/src/lang.rs.
public enum Lang
{
    En,
    Bn,
}

public static class LangExtensions
{
    public static string Tag(this Lang lang) => lang == Lang.Bn ? "bn" : "en";

    public static Lang FromTag(string tag) =>
        tag.Trim().Equals("bn", StringComparison.OrdinalIgnoreCase) ? Lang.Bn : Lang.En;

    /// ASCII → Bengali numerals (lang.rs::digits), used by count strings in the bn UI.
    public static string Digits(this Lang lang, string text)
    {
        if (lang != Lang.Bn)
            return text;
        var sb = new System.Text.StringBuilder(text.Length);
        foreach (var c in text)
            sb.Append(c is >= '0' and <= '9' ? (char)('\u09E6' + (c - '0')) : c);
        return sb.ToString();
    }
}

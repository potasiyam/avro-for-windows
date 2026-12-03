namespace AvroKeyboardConfig.Core;

/// 1:1 mirror of crates/config/src/presets.rs — the 8 live phonetic/suggestion
/// fields move per preset; fixed-layout flags and LatinPreedit are never touched.
public enum Preset { Classic, DictFirst, Typewriter }

public static class Presets
{
    public static string Label(Preset p) => p switch
    {
        Preset.Classic => "Classic Avro",
        Preset.DictFirst => "Dictionary default",
        _ => "Typewriter",
    };

    public static string Describe(Preset p) => p switch
    {
        Preset.Classic => "Classic Avro. Character-default suggestions.",
        Preset.DictFirst => "Dictionary-default suggestions.",
        _ => "Typewriter. Char-only. No suggestion window.",
    };

    public static void Apply(EngineOptions o, Preset preset)
    {
        o.Autocorrect = true;
        o.EnableJoNukta = false;
        o.PipeToDot = true;
        o.FollowCaret = true;
        o.ShowPrevWindow = true;
        o.TabBrowsing = true;
        o.SaveCandidate = true;
        o.PhoneticMode = PhoneticMode.Char;
        switch (preset)
        {
            case Preset.DictFirst:
                o.PhoneticMode = PhoneticMode.Dict;
                break;
            case Preset.Typewriter:
                o.PhoneticMode = PhoneticMode.OnlyChar;
                o.ShowPrevWindow = false;
                o.TabBrowsing = false;
                o.SaveCandidate = false;
                break;
        }
    }

    /// Which preset (if any) the current options equal, over exactly the 8
    /// fields Apply writes. null = Custom.
    public static Preset? Detect(EngineOptions opts)
    {
        foreach (var p in new[] { Preset.Classic, Preset.DictFirst, Preset.Typewriter })
        {
            var probe = new EngineOptions();
            Apply(probe, p);
            if (Same(probe, opts))
                return p;
        }
        return null;
    }

    static bool Same(EngineOptions a, EngineOptions b) =>
        a.PhoneticMode == b.PhoneticMode
        && a.Autocorrect == b.Autocorrect
        && a.EnableJoNukta == b.EnableJoNukta
        && a.PipeToDot == b.PipeToDot
        && a.ShowPrevWindow == b.ShowPrevWindow
        && a.TabBrowsing == b.TabBrowsing
        && a.FollowCaret == b.FollowCaret
        && a.SaveCandidate == b.SaveCandidate;
}

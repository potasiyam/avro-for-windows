namespace AvroKeyboardConfig.Core;

/// Pane-footer hotkey hint: the combo switches TO the opposite of the
/// current input mode — English active → "switches to Bangla", Bangla
/// active → "switches to English"; unknown mode → neutral wording.
public static class FooterHint
{
    public static string KeyFor(bool? banglaActive) => banglaActive switch
    {
        true => "footer_switches_to_english_fmt",
        false => "footer_switches_to_bangla_fmt",
        _ => "footer_switches_mode_fmt",
    };

    public static string For(string combo, bool? banglaActive) =>
        string.Format(Strings.S(KeyFor(banglaActive)), combo);
}

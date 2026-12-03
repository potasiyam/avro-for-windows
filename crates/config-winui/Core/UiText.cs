namespace AvroKeyboardConfig.Core;

/// Presentation helpers over the generated string catalog.
public static class UiText
{
    /// The Rust catalog stores EN section headers in display caps ("STATUS",
    /// "GO TO", "MODE-SWITCH HOTKEY" — the GPUI mockup style); the native
    /// Settings look uses title case. Bengali values carry no case and pass
    /// through untouched.
    public static string Section(string key)
    {
        var s = Strings.S(key);
        var words = s.Split(' ');
        for (int i = 0; i < words.Length; i++)
        {
            var w = words[i];
            if (w.Length > 1 && w.All(c => c is >= 'A' and <= 'Z' or '-'))
                words[i] = char.ToUpperInvariant(w[0]) + w[1..].ToLowerInvariant();
        }
        return string.Join(' ', words);
    }
}

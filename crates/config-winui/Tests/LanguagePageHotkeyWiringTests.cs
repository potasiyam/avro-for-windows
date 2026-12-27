using Xunit;

namespace AvroKeyboardConfig.Core.Tests;

/// Issue #115: the instant OK toast stays, and exactly one error-toast site
/// (inside the registration watch) can supersede it on a confirmed failure.
public class LanguagePageHotkeyWiringTests
{
    [Fact]
    public void Error_toast_for_failed_registration_appears_exactly_once()
    {
        var code = Code();
        Assert.Equal(1, Count(code, "ShowError(Strings.S(\"msg_hotkey_register_failed\"))"));
    }

    [Fact]
    public void Watch_is_called_once_and_defined_once()
    {
        var code = Code();
        Assert.Equal(2, Count(code, "WatchHotkeyRegistration("));
        Assert.Contains("WatchHotkeyRegistration(vk.Value, mods);", code, StringComparison.Ordinal);
    }

    [Fact]
    public void Instant_ok_toast_is_kept()
    {
        Assert.Contains("msg_hotkey_saved", Code(), StringComparison.Ordinal);
    }

    static int Count(string haystack, string needle)
    {
        int count = 0, at = 0;
        while ((at = haystack.IndexOf(needle, at, StringComparison.Ordinal)) >= 0)
        {
            count++;
            at += needle.Length;
        }
        return count;
    }

    static string Code() => File.ReadAllText(Path.Combine(AppDir(), "Pages", "LanguagePage.xaml.cs"));

    static string AppDir()
    {
        for (var d = new DirectoryInfo(AppContext.BaseDirectory); d is not null; d = d.Parent)
            if (File.Exists(Path.Combine(d.FullName, "AvroKeyboardConfig.csproj")))
                return d.FullName;
        throw new InvalidOperationException(
            "AvroKeyboardConfig.csproj not found above the test output");
    }
}

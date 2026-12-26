using System.Text.RegularExpressions;
using Xunit;

namespace AvroKeyboardConfig.Core.Tests;

/// Issue #104: the radio handlers must return early when the selection is
/// unchanged, so a deferred SelectionChanged after the IsLoading guard is
/// cleared does not re-save / re-toast on page load. Source-wiring asserts:
/// the WinUI page cannot be constructed in a unit test.
public class LanguagePageLoadGuardTests
{
    const string LocaleGuardPattern = @"if\s*\(\s*tag\s*==\s*Persist\.LoadLocaleTag\(\)\s*\)\s*return;";
    const string LangGuardPattern = @"if\s*\(\s*lang\s*==\s*Strings\.Current\s*\)\s*return;";
    const string IsLoadingGuardPattern = @"if\s*\(\s*IsLoading\s*\)\s*return;";

    [Fact]
    public void Locale_handler_returns_early_on_unchanged_tag_before_save_and_toast()
    {
        var body = HandlerBody(Code(), "LocaleGroup_SelectionChanged");
        Assert.Equal(1, Count(body, LocaleGuardPattern));
        var guardIndex = MatchIndex(body, LocaleGuardPattern);
        Assert.True(guardIndex >= 0);
        var saveIndex = body.IndexOf("Persist.SaveLocaleTag(tag)", StringComparison.Ordinal);
        Assert.True(saveIndex >= 0);
        Assert.True(guardIndex < saveIndex);
        var toastIndex = body.IndexOf("msg_locale_entry_fmt", StringComparison.Ordinal);
        Assert.True(toastIndex >= 0);
        Assert.True(guardIndex < toastIndex);
    }

    [Fact]
    public void Lang_handler_returns_early_on_unchanged_lang_before_SetLang()
    {
        var body = HandlerBody(Code(), "LangGroup_SelectionChanged");
        Assert.Equal(1, Count(body, LangGuardPattern));
        var guardIndex = MatchIndex(body, LangGuardPattern);
        Assert.True(guardIndex >= 0);
        Assert.Equal(1, Count(body, @"Strings\.SetLang\("));
        var setLangIndex = body.IndexOf("Strings.SetLang(", StringComparison.Ordinal);
        Assert.True(setLangIndex >= 0);
        Assert.True(guardIndex < setLangIndex);
    }

    [Fact]
    public void Both_radio_handlers_keep_the_IsLoading_guard_first()
    {
        var langBody = HandlerBody(Code(), "LangGroup_SelectionChanged");
        Assert.Equal(1, Count(langBody, IsLoadingGuardPattern));
        Assert.True(MatchIndex(langBody, IsLoadingGuardPattern) < MatchIndex(langBody, LangGuardPattern));

        var localeBody = HandlerBody(Code(), "LocaleGroup_SelectionChanged");
        Assert.Equal(1, Count(localeBody, IsLoadingGuardPattern));
        Assert.True(MatchIndex(localeBody, IsLoadingGuardPattern) < MatchIndex(localeBody, LocaleGuardPattern));
    }

    /// The settings app's source folder: walk up from the test binary to the
    /// folder that owns AvroKeyboardConfig.csproj.
    static string AppDir()
    {
        for (var d = new DirectoryInfo(AppContext.BaseDirectory); d is not null; d = d.Parent)
        {
            if (File.Exists(Path.Combine(d.FullName, "AvroKeyboardConfig.csproj")))
                return d.FullName;
        }
        throw new InvalidOperationException(
            "AvroKeyboardConfig.csproj not found above the test output");
    }

    static string Code() => File.ReadAllText(Path.Combine(AppDir(), "Pages", "LanguagePage.xaml.cs"));

    static int Count(string source, string pattern, RegexOptions options = RegexOptions.None)
        => Regex.Matches(source, pattern, options).Count;

    static int MatchIndex(string source, string pattern)
        => Regex.Match(source, pattern).Index;

    static string HandlerBody(string code, string name)
    {
        var m = Regex.Match(code,
            $@"void\s+{name}\s*\([^)]*\)(?<body>.*?)\r?\n    \}}", RegexOptions.Singleline);
        Assert.True(m.Success, $"{name} body not found");
        var body = m.Groups["body"].Value;
        Assert.False(string.IsNullOrWhiteSpace(body));
        return body;
    }
}

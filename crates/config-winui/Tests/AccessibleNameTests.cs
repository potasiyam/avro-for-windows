using System.Text.RegularExpressions;
using Xunit;

namespace AvroKeyboardConfig.Core.Tests;

/// <summary>
/// Issue #103 guard: an element's UIA accessible name must match its visible
/// label. The WinUI shell cannot be instantiated in this test project (same
/// constraint as MainWindowPaneWiringTests), so these are source scans with
/// exact counts: the toggles named in #103 bind AutomationProperties.Name
/// to the SAME catalog string as its card Header, no XAML carries the old
/// mismatched literals, nav items get explicit names, and the template's
/// decorative PaneTitleTextBlock is hidden from accessibility.
/// </summary>
public class AccessibleNameTests
{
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

    static string Read(params string[] parts)
        => File.ReadAllText(Path.Combine(new[] { AppDir() }.Concat(parts).ToArray()));

    static int Count(string source, string pattern)
        => Regex.Matches(source, pattern).Count;

    static int CountLiteral(string source, string literal)
        => Regex.Matches(source, Regex.Escape(literal)).Count;

    // toggle field + its SettingsCard + the catalog key shared by the
    // card's visible Header and the toggle's a11y name
    [Theory]
    [InlineData("LearnToggle", "LearnCard", "remember_title", "DictionaryPage")]
    [InlineData("PerAppToggle", "PerAppCard", "perapp_title", "LanguagePage")]
    [InlineData("PillToggle", "PillCard", "pill_title", "LanguagePage")]
    [InlineData("TkbAwareToggle", "TkbCard", "tkb_title", "LanguagePage")]
    [InlineData("StartupToggle", "StartupCard", "startup_title", "LanguagePage")]
    public void Toggle_a11y_name_uses_the_visible_header_string(string toggle, string card, string key, string page)
    {
        var code = Read("Pages", page + ".xaml.cs");
        // Header and a11y name bind the SAME catalog string, exactly once each.
        Assert.Equal(1, CountLiteral(code, $"{card}.Header = Strings.S(\"{key}\")"));
        Assert.Equal(1, CountLiteral(code, $"AutomationProperties.SetName({toggle}, Strings.S(\"{key}\"))"));
    }

    [Theory]
    [InlineData("LearnToggle", "DictionaryPage")]
    [InlineData("PerAppToggle", "LanguagePage")]
    [InlineData("PillToggle", "LanguagePage")]
    [InlineData("TkbAwareToggle", "LanguagePage")]
    [InlineData("StartupToggle", "LanguagePage")]
    public void Toggle_xaml_carries_no_hardcoded_a11y_name(string toggle, string page)
    {
        var xaml = Read("Pages", page + ".xaml");
        // The toggle line in XAML must not override the name (code-behind owns it).
        var line = xaml.Split('\n')
            .Single(l => l.Contains($"x:Name=\"{toggle}\"", StringComparison.Ordinal));
        Assert.DoesNotContain("AutomationProperties.Name", line);
    }

    [Fact]
    public void Old_mismatched_a11y_literals_are_gone_from_all_xaml()
    {
        var all = string.Join("\n",
            Directory.EnumerateFiles(AppDir(), "*.xaml", SearchOption.AllDirectories)
                .Where(f => !f.Split(Path.DirectorySeparatorChar)
                    .Any(seg => seg is "obj" or "bin"))
                .Select(f => File.ReadAllText(f)));
        foreach (var stale in new[]
        {
            "Learn words as you type",
            "Use a different input method for each app window",
            "Touch mode pill",
            "Touch keyboard state in the tray",
            "Start with Windows",
        })
        {
            Assert.DoesNotContain($"AutomationProperties.Name=\"{stale}\"", all);
        }
    }

    [Theory]
    [InlineData("NavHome", "nav_home")]
    [InlineData("NavTyping", "nav_typing")]
    [InlineData("NavDictionary", "nav_dictionary")]
    [InlineData("NavLanguage", "nav_language")]
    [InlineData("NavPlayground", "nav_playground")]
    [InlineData("NavAbout", "nav_about")]
    public void Nav_items_get_explicit_a11y_names_matching_their_labels(string item, string key)
    {
        var code = Read("MainWindow.xaml.cs");
        Assert.Equal(1, CountLiteral(code, $"AutomationProperties.SetName({item}, Strings.S(\"{key}\"))"));
    }

    [Fact]
    public void Decorative_pane_title_is_hidden_from_accessibility()
    {
        var code = Read("MainWindow.xaml.cs");
        Assert.Equal(1, Count(code, @"""PaneTitleTextBlock"""));
        Assert.Equal(1, Count(code, @"SetAccessibilityView\("));
        Assert.Equal(1, Count(code, @"AccessibilityView\.Content\)"));
        // Load-bearing: Content alone does not drop the leaf TextBlock from
        // the UIA control view (verified live) — the collapse must stay.
        Assert.Equal(1, CountLiteral(code, "title.Visibility = Visibility.Collapsed"));
    }
}

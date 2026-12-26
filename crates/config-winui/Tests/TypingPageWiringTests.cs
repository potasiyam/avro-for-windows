using Xunit;

namespace AvroKeyboardConfig.Core.Tests;

/// Issue #109: all four Typing sections start expanded. Collapsed expanders
/// never realize their ItemsHeader content on the Win10 floor (no cards in
/// the tree, header clicks inert), so a collapsed-by-default section is
/// unreachable there. This scan pins the attributes against silent cleanup.
public class TypingPageWiringTests
{
    [Fact]
    public void All_four_typing_sections_start_expanded()
    {
        var xaml = Xaml();
        foreach (var name in new[] { "PhoneticExpander", "SuggestionsExpander", "ExperimentalExpander", "CompatExpander" })
            Assert.Contains(
                $"<settings:SettingsExpander x:Name=\"{name}\" IsExpanded=\"True\">",
                xaml, StringComparison.Ordinal);
    }

    [Fact]
    public void Custom_chip_renders_the_catalog_string()
    {
        // #109: the chip must show the catalog's chip_custom ("Custom layout"),
        // not a bare hard-coded label. Visibility itself is preset-dependent
        // live state (Presets.Detect), which stays untouched here.
        var code = Code();
        Assert.Contains("CustomChipText.Text = Strings.S(\"chip_custom\");", code, StringComparison.Ordinal);
    }

    static string Code() => File.ReadAllText(Path.Combine(AppDir(), "Pages", "TypingPage.xaml.cs"));

    static string Xaml() => File.ReadAllText(Path.Combine(AppDir(), "Pages", "TypingPage.xaml"));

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
}

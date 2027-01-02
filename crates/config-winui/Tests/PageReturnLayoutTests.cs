using Xunit;

namespace AvroKeyboardConfig.Core.Tests;

/// Issue #166: returning to the cached Typing page broke the SettingsExpander
/// sections. These pin the recovery rules and the page wiring; the visual
/// round trip itself needs UI Automation in an interactive run.
public class PageReturnLayoutTests
{
    // ---- the rules -----------------------------------------------------------

    [Theory]
    [InlineData(false, false)] // first visit: the normal first-load measure runs
    [InlineData(true, true)]   // cached re-entry: the deferred recovery must run
    public void Recovery_runs_only_on_a_re_entry(bool shownBefore, bool expected)
        => Assert.Equal(expected, PageReturnLayout.NeedsRecovery(shownBefore));

    [Fact]
    public void Expanded_section_is_collapsed_then_re_expanded()
        => Assert.Equal([false, true], PageReturnLayout.ExpandedStateSequence(true));

    [Fact]
    public void Collapsed_section_is_left_alone()
        => Assert.Empty(PageReturnLayout.ExpandedStateSequence(false));

    // ---- Typing page wiring (source scans: no XAML tree in a unit test) -------

    [Fact]
    public void Cached_typing_page_recovers_layout_on_navigation()
    {
        var xaml = TypingXaml();
        Assert.Contains("NavigationCacheMode=\"Required\"", xaml, StringComparison.Ordinal);

        var code = TypingCode();
        Assert.Contains("protected override void OnNavigatedTo(NavigationEventArgs e)", code, StringComparison.Ordinal);
        Assert.Contains("PageReturnLayout.NeedsRecovery(_shownOnce)", code, StringComparison.Ordinal);
        Assert.Contains("PageReturnLayout.ExpandedStateSequence(expander.IsExpanded)", code, StringComparison.Ordinal);
        Assert.Contains("PageColumn.InvalidateMeasure();", code, StringComparison.Ordinal);
        Assert.Contains("PageScroll.UpdateLayout();", code, StringComparison.Ordinal);
    }

    /// The #6 workaround (cards in ItemsHeader, not the virtualizing Items
    /// repeater) is what gives the re-measure a real content height. A
    /// recovery that "simplifies" the XAML back to Items must fail here.
    [Fact]
    public void ItemsHeader_workaround_is_not_regressed()
    {
        var xaml = TypingXaml();
        Assert.DoesNotContain("<settings:SettingsExpander.Items>", xaml, StringComparison.Ordinal);
        Assert.Equal(4, Count(xaml, "<settings:SettingsExpander.ItemsHeader>"));
    }

    static int Count(string haystack, string needle)
    {
        int n = 0;
        for (int i = haystack.IndexOf(needle, StringComparison.Ordinal);
             i >= 0;
             i = haystack.IndexOf(needle, i + needle.Length, StringComparison.Ordinal))
            n++;
        return n;
    }

    static string TypingCode() => File.ReadAllText(Path.Combine(AppDir(), "Pages", "TypingPage.xaml.cs"));

    static string TypingXaml() => File.ReadAllText(Path.Combine(AppDir(), "Pages", "TypingPage.xaml"));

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

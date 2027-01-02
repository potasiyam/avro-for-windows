using System.Text.RegularExpressions;
using Xunit;

namespace AvroKeyboardConfig.Core.Tests;

/// Issue #109: all four Typing sections start expanded. Collapsed expanders
/// never realize their ItemsHeader content on the Win10 floor (no cards in
/// the tree, header clicks inert), so a collapsed-by-default section is
/// unreachable there. This scan pins the attributes against silent cleanup.
/// Issue #166 adds the cached-re-entry recovery wiring; these are source
/// scans because a unit test has no XAML tree.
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

    /// The recovery array in RecoverExpanderLayout is hand-named, while the
    /// ItemsHeader count test only counts tags. A fifth Typing section added
    /// with its ItemsHeader (count bumped to 5) would keep both tests green
    /// even though the recovery never touches it - that section would stay
    /// broken after a cached re-entry. Compare the name sets exactly, both
    /// directions: a missing section and a stale name both fail.
    [Fact]
    public void Recovery_covers_every_typing_section()
    {
        // Match the x:Name attribute wherever it sits inside the tag - a
        // section written with a different attribute order must still be
        // seen, or set equality passes while the section is never recovered.
        var xaml = Xaml();
        var declared = new HashSet<string>(
            Regex.Matches(xaml, "<settings:SettingsExpander\\b[^>]*?\\sx:Name=\"([^\"]+)\"")
                .Select(m => m.Groups[1].Value),
            StringComparer.Ordinal);

        Assert.NotEmpty(declared);

        const string arrayStart = "foreach (var expander in new[] {";
        var code = Code();
        int at = code.IndexOf(arrayStart, StringComparison.Ordinal);
        Assert.True(at >= 0, "recovery array not found in RecoverExpanderLayout");
        int open = at + arrayStart.Length;
        var recovered = new HashSet<string>(
            code[open..code.IndexOf('}', open)]
                .Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries),
            StringComparer.Ordinal);

        Assert.True(
            declared.SetEquals(recovered),
            "recovery list differs from the XAML: only in XAML: "
            + string.Join(", ", declared.Except(recovered).Order())
            + "; only in recovery: "
            + string.Join(", ", recovered.Except(declared).Order()));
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

    /// #166: the cached page re-enters the tree without a first-load measure.
    /// The recovery only helps if it is actually enqueued on re-entry (and
    /// only then), so pin the guard and the deferred callback too - deleting
    /// the enqueue or flipping the guard must fail here.
    [Fact]
    public void Cached_typing_page_recovers_layout_on_navigation()
    {
        var xaml = Xaml();
        Assert.Contains("NavigationCacheMode=\"Required\"", xaml, StringComparison.Ordinal);

        var code = Code();
        Assert.Contains("protected override void OnNavigatedTo(NavigationEventArgs e)", code, StringComparison.Ordinal);
        Assert.Contains("PageReturnLayout.NeedsRecovery(_shownOnce)", code, StringComparison.Ordinal);
        Assert.Contains("_shownOnce = true;", code, StringComparison.Ordinal);
        Assert.Contains("if (reentry)", code, StringComparison.Ordinal);
        Assert.Contains("DispatcherQueue.TryEnqueue(DispatcherQueuePriority.Low, RecoverExpanderLayout);", code, StringComparison.Ordinal);

        // The deferred callback must not touch a page that already unloaded,
        // and must restore the offset the collapse/expand passes clamp.
        Assert.Contains("if (!IsLoaded)", code, StringComparison.Ordinal);
        // ...and a callback that ran before Loaded must not drop the recovery:
        // it retries once on Loaded (one-shot, no duplicate handlers).
        Assert.Contains("Loaded -= RetryRecoveryOnLoaded;", code, StringComparison.Ordinal);
        Assert.Contains("Loaded += RetryRecoveryOnLoaded;", code, StringComparison.Ordinal);
        Assert.Contains("void RetryRecoveryOnLoaded(object sender, RoutedEventArgs e)", code, StringComparison.Ordinal);
        Assert.Contains("double offset = PageScroll.VerticalOffset;", code, StringComparison.Ordinal);
        Assert.Contains("PageScroll.ChangeView(null, offset, null, disableAnimation: true);", code, StringComparison.Ordinal);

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
        var xaml = Xaml();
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

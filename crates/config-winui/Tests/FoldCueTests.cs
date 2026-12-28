using System.Globalization;
using System.Text.RegularExpressions;
using Xunit;

namespace AvroKeyboardConfig.Core.Tests;

/// Issue #111: two texts read as 1 px / 9 px slivers in UI Automation ("No
/// apps hidden." on Language & Keys, the Database.db3 path on Home's status
/// row). The layout is fine - the rects are clipped at the page ScrollViewer's
/// fold. The fix is the below-fold cue (shared rule in Core.ScrollCue,
/// Controls.FoldCue for the WinUI side); these tests pin the rule, the
/// Language page wiring, and the "no fixed text height" invariant that a real
/// collapse would need.
public class FoldCueTests
{
    // ---- the rule -----------------------------------------------------------

    [Theory]
    [InlineData(0, 0)]      // nothing to scroll
    [InlineData(0.4, 0)]    // sub-pixel extent remainder: not "more below"
    [InlineData(10, 10)]    // exactly at the end
    [InlineData(10, 9.5)]   // within the 1 px epsilon of the end
    public void Cue_is_hidden_when_nothing_more_lies_below(double scrollable, double offset)
        => Assert.False(ScrollCue.ShouldShow(scrollable, offset));

    [Theory]
    [InlineData(10, 0)]
    [InlineData(10, 4.5)]
    [InlineData(1139, 0)]   // the real Home extent measured in the #111 audit
    public void Cue_shows_while_the_page_can_scroll_down(double scrollable, double offset)
        => Assert.True(ScrollCue.ShouldShow(scrollable, offset));

    [Fact]
    public void Band_height_is_a_usable_positive_constant()
        => Assert.True(ScrollCue.BandHeight > 0);

    // ---- Language page wiring (source scans: no XAML tree in a unit test) ---

    [Fact]
    public void Xaml_declares_the_cue_once_as_a_scrollviewer_sibling()
    {
        var xaml = PageXaml("LanguagePage.xaml");
        Assert.Equal(1, Count(xaml, @"x:Name=""MoreBelow"""));
        var column = xaml.IndexOf("x:Name=\"PageColumn\"", StringComparison.Ordinal);
        var scrollerClose = xaml.IndexOf("</ScrollViewer>", StringComparison.Ordinal);
        var cue = xaml.IndexOf("x:Name=\"MoreBelow\"", StringComparison.Ordinal);
        Assert.True(column >= 0);
        Assert.True(scrollerClose >= 0);
        Assert.True(cue >= 0);
        // Sibling in document order after the ScrollViewer's close - never a
        // child of PageColumn, whose entrance stagger would animate it.
        Assert.True(column < cue);
        Assert.True(scrollerClose < cue);
    }

    [Fact]
    public void Xaml_band_matches_the_shared_constant_and_is_decorative()
    {
        var band = CueElement();
        var height = Regex.Match(band, @"Height=""(?<h>[0-9.]+)""").Groups["h"].Value;
        Assert.Equal(ScrollCue.BandHeight, double.Parse(height, CultureInfo.InvariantCulture));
        Assert.Equal(1, Count(band, @"VerticalAlignment=""Bottom"""));
        Assert.Equal(1, Count(band, @"IsHitTestVisible=""False"""));
        Assert.Equal(1, Count(band, @"Visibility=""Collapsed"""));
        Assert.Equal(1, Count(band, @"Background=""\{ThemeResource MoreBelowFade\}"""));
    }

    [Fact]
    public void App_resources_have_a_fade_brush_for_every_theme_key()
    {
        var app = File.ReadAllText(Path.Combine(AppDir(), "App.xaml"));
        // Light, Dark, HighContrast and the Default fallback: a ThemeResource
        // lookup with no entry for the active theme throws at page load.
        Assert.Equal(4, Count(app, @"x:Key=""MoreBelowFade"""));
        Assert.Equal(1, Count(app, @"x:Key=""HighContrast"""));
        Assert.Equal(1, Count(app, @"x:Key=""Default"""));
        Assert.Equal(1, Count(app, @"GradientStop Color=""#FFF3F3F3""")); // Light, background
        Assert.Equal(1, Count(app, @"GradientStop Color=""#FF202020""")); // Dark, background
        // High contrast follows the system window colour, not a hardcoded hex.
        Assert.Equal(1, Count(app,
            @"GradientStop Color=""\{ThemeResource SystemColorWindowColor\}"""));
    }

    [Fact]
    public void Cue_visibility_is_recomputed_on_view_changed_and_resize()
    {
        Assert.Equal(1, Count(PageXaml("LanguagePage.xaml"),
            @"ViewChanged=""PageScroll_ViewChanged"""));
        var code = PageCode("LanguagePage.xaml.cs");
        Assert.Equal(1, Count(code,
            @"void\s+PageScroll_ViewChanged[^{]*=>\s*UpdateFoldCue\(\);"));
        Assert.Equal(1, Count(code, @"PageScroll\.SizeChanged\s*\+="));
        Assert.Equal(1, Count(code, @"void\s+UpdateFoldCue\(\)\s*=>\s*FoldCue\.Update\(PageScroll,\s*MoreBelow\);"));
    }

    [Fact]
    public void Cue_updates_after_string_swap_and_list_rebuild()
    {
        // ApplyStrings re-wraps every card; RemovePillApp rebuilds the hidden
        // apps list. Both change the extent without a scroll or a resize.
        Assert.True(Count(PageCode("LanguagePage.xaml.cs"), @"UpdateFoldCue\(\);") >= 3);
    }

    [Fact]
    public void Fold_helper_delegates_the_decision_to_the_core_rule()
    {
        var helper = File.ReadAllText(Path.Combine(AppDir(), "Controls", "FoldCue.cs"));
        Assert.Equal(1, Count(helper, @"ScrollCue\.ShouldShow\(scroll\.ScrollableHeight,\s*scroll\.VerticalOffset\)"));
    }

    // ---- the invariant behind the suspected root cause ----------------------

    [Fact]
    public void No_page_pins_a_text_block_to_a_fixed_height()
    {
        // A fixed Height / MaxHeight on a TextBlock is the one XAML shape that
        // really does clip text to a sliver (a star row sized to 0, a capped
        // Auto row). Every page text must keep its natural height.
        var offenders = new List<string>();
        foreach (var file in Directory.GetFiles(Path.Combine(AppDir(), "Pages"), "*.xaml"))
        {
            foreach (Match m in Regex.Matches(
                File.ReadAllText(file), @"<TextBlock\b(?<attrs>[^>]*)>", RegexOptions.Singleline))
            {
                var attrs = m.Groups["attrs"].Value;
                if (Regex.IsMatch(attrs, @"\b(Height|MaxHeight)\s*="))
                    offenders.Add($"{Path.GetFileName(file)}: <TextBlock{attrs}>");
            }
        }
        Assert.True(offenders.Count == 0, string.Join(Environment.NewLine, offenders));
    }

    // ---- helpers -----------------------------------------------------------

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

    static string PageXaml(string file) => File.ReadAllText(Path.Combine(AppDir(), "Pages", file));

    static string PageCode(string file) => File.ReadAllText(Path.Combine(AppDir(), "Pages", file));

    static string CueElement()
    {
        var match = Regex.Match(PageXaml("LanguagePage.xaml"),
            @"<Border\s+x:Name=""MoreBelow""(?<attrs>.*?)/>", RegexOptions.Singleline);
        Assert.True(match.Success, "MoreBelow Border not found in LanguagePage.xaml");
        return match.Value;
    }

    static int Count(string source, string pattern, RegexOptions options = RegexOptions.None)
        => Regex.Matches(source, pattern, options).Count;
}

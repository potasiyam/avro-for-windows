using System.Text.RegularExpressions;
using Xunit;

namespace AvroKeyboardConfig.Core.Tests;

/// Issue #110: at the default open size the Display and Recovery sections
/// sit below the fold with no hint that more content exists. The fix is a
/// decorative bottom-fade Border, sibling of the Home page's PageScroll,
/// visible exactly while the page can scroll downward. These are
/// source-wiring asserts: the WinUI page cannot be constructed in a unit
/// test.
public class HomeScrollCueTests
{
    [Fact]
    public void Xaml_declares_the_cue_once_as_a_scrollviewer_sibling()
    {
        var xaml = Xaml();
        Assert.Equal(1, Count(xaml, @"x:Name=""MoreBelow"""));
        var column = xaml.IndexOf("x:Name=\"PageColumn\"", StringComparison.Ordinal);
        var scrollerClose = xaml.IndexOf("</ScrollViewer>", StringComparison.Ordinal);
        var cue = xaml.IndexOf("x:Name=\"MoreBelow\"", StringComparison.Ordinal);
        Assert.True(column >= 0);
        Assert.True(scrollerClose >= 0);
        Assert.True(cue >= 0);
        // Sibling in document order after the ScrollViewer's close — never a
        // child of PageColumn, whose entrance stagger would animate it.
        Assert.True(column < cue);
        Assert.True(scrollerClose < cue);
    }

    [Fact]
    public void Xaml_hides_the_cue_from_hit_testing()
        => Assert.Equal(1, Count(MoreBelowElement(), @"IsHitTestVisible=""False"""));

    [Fact]
    public void Xaml_fades_from_clear_to_the_theme_background_in_both_themes()
    {
        var xaml = Xaml();
        // WinUI GradientStop has no Opacity, so each theme's brush carries
        // the alpha in the colors themselves (Light/Dark ThemeDictionaries).
        Assert.Equal(1, Count(xaml, @"GradientStop Color=""#00F3F3F3""")); // Light, clear
        Assert.Equal(1, Count(xaml, @"GradientStop Color=""#FFF3F3F3""")); // Light, background
        Assert.Equal(1, Count(xaml, @"GradientStop Color=""#00202020""")); // Dark, clear
        Assert.Equal(1, Count(xaml, @"GradientStop Color=""#FF202020""")); // Dark, background
        Assert.Equal(1, Count(xaml, @"Background=""\{ThemeResource MoreBelowFade\}"""));
    }

    [Fact]
    public void Xaml_has_a_brush_for_every_theme_key()
    {
        var xaml = Xaml();
        // Light, Dark, HighContrast and the Default fallback. A ThemeResource
        // lookup with no entry for the active theme throws at page load, so a
        // missing key breaks Home for exactly the high-contrast users.
        Assert.Equal(4, Count(xaml, @"x:Key=""MoreBelowFade"""));
        Assert.Equal(1, Count(xaml, @"x:Key=""HighContrast"""));
        Assert.Equal(1, Count(xaml, @"x:Key=""Default"""));
        // High contrast follows the system window colour, not a hardcoded hex.
        Assert.Equal(1, Count(xaml,
            @"GradientStop Color=""\{ThemeResource SystemColorWindowColor\}"""));
    }

    [Fact]
    public void Cue_visibility_is_recomputed_on_view_changed()
    {
        Assert.Equal(1, Count(Xaml(), @"ViewChanged=""PageScroll_ViewChanged"""));
        Assert.Equal(1, Count(Code(), @"void\s+PageScroll_ViewChanged"));
        Assert.Equal(1, Count(Code(),
            @"void\s+PageScroll_ViewChanged[^{]*=>\s*UpdateScrollAffordance\(\);"));
    }

    [Fact]
    public void Cue_updates_after_reprobe_and_language_flip()
    {
        var code = Code();
        Assert.Equal(1, Count(code, @"void\s+UpdateScrollAffordance"));
        // Ctor subscription (resize + language-flip re-wrap) + view-changed
        // handler + ApplyStrings tail + Reprobe tail.
        Assert.True(Count(code, @"UpdateScrollAffordance\(\);") >= 4);
        Assert.Equal(1, Count(code,
            @"PageScroll\.SizeChanged \+= \(_, _\) => UpdateScrollAffordance\(\);"));
        Assert.Equal(1, Count(code,
            @"Reprobe\(\);\s*\r?\n\s*UpdateScrollAffordance\(\);"));
        Assert.Equal(1, Count(code,
            @"UpdateHealthHero\(DoctorChecks\.RunAll\(Persist\.LoadLocaleTag\(\)\)\);\s+UpdateScrollAffordance\(\);"));
    }

    [Fact]
    public void Epsilons_guard_the_borderline_no_scroll_case()
    {
        var code = Code();
        Assert.Equal(1, Count(code, @"ScrollableHeight\s*>\s*1"));
        Assert.Equal(1, Count(code, @"ScrollableHeight\s*-\s*1"));
        Assert.Equal(1, Count(code, @"VerticalOffset\s*<\s*PageScroll\.ScrollableHeight"));
        Assert.Equal(1, Count(code, @"MoreBelow\.Visibility\s*="));
    }

    /// The MoreBelow Border element, from its opening tag through its
    /// closing tag. The first </Border> after it is its own close — the
    /// Border.Background property element never produces a </Border>.
    static string MoreBelowElement()
    {
        var xaml = Xaml();
        var name = xaml.IndexOf("x:Name=\"MoreBelow\"", StringComparison.Ordinal);
        Assert.True(name >= 0, "MoreBelow not found in HomePage.xaml");
        var start = xaml.LastIndexOf("<Border", name, StringComparison.Ordinal);
        var end = xaml.IndexOf("</Border>", name, StringComparison.Ordinal);
        Assert.True(start >= 0 && end > start, "MoreBelow Border element not delimited");
        return xaml[start..(end + "</Border>".Length)];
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

    static string Code() => File.ReadAllText(Path.Combine(AppDir(), "Pages", "HomePage.xaml.cs"));

    static string Xaml() => File.ReadAllText(Path.Combine(AppDir(), "Pages", "HomePage.xaml"));

    static int Count(string source, string pattern, RegexOptions options = RegexOptions.None)
        => Regex.Matches(source, pattern, options).Count;
}

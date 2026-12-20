using System.Text.RegularExpressions;
using Xunit;

namespace AvroKeyboardConfig.Core.Tests;

/// Issue #97: the shell's pane-layout logic must stay wired to every pane
/// state event (not just DisplayModeChanged) and must read IsPaneOpen, so a
/// wide-window hamburger collapse hides the footer. These are source-wiring
/// asserts: the WinUI shell cannot be constructed in a unit test.
public class MainWindowPaneWiringTests
{
    [Theory]
    [InlineData("DisplayModeChanged")]
    [InlineData("PaneOpening")]
    [InlineData("PaneOpened")]
    [InlineData("PaneClosing")]
    [InlineData("PaneClosed")]
    public void Pane_state_event_is_wired_once_through_the_dispatcher(string evt)
        => Assert.Equal(1, Count(Code(),
            $@"Nav\.{evt}\s*\+=\s*[^;]*DispatcherQueue\.TryEnqueue\(ApplyPaneLayout\)"));

    [Fact]
    public void Layout_is_deferred_from_every_event_and_applied_once_initially()
    {
        var code = Code();
        Assert.Equal(5, Count(code, @"DispatcherQueue\.TryEnqueue\(ApplyPaneLayout\)"));
        Assert.Equal(1, Count(code, @"^[ \t]*ApplyPaneLayout\(\);[ \t]*\r?$", RegexOptions.Multiline));
        Assert.Equal(1, Count(code, @"void\s+ApplyPaneLayout\s*\(\s*\)"));
    }

    [Fact]
    public void Layout_maps_the_display_mode_and_reads_IsPaneOpen_through_the_helper()
    {
        var body = ApplyPaneLayoutBody(Code());
        Assert.Equal(1, Count(body, @"NavigationViewDisplayMode\.Minimal\s*=>\s*NavPaneMode\.Minimal"));
        Assert.Equal(1, Count(body, @"NavigationViewDisplayMode\.Compact\s*=>\s*NavPaneMode\.Compact"));
        Assert.Equal(1, Count(body, @"_\s*=>\s*NavPaneMode\.Expanded"));
        Assert.Equal(1, Count(body, @"NavPaneLayout\.For\(\s*mode\s*,\s*Nav\.IsPaneOpen\s*\)"));
    }

    [Fact]
    public void Layout_drives_the_content_inset_and_the_footer_visibility()
    {
        var code = Code();
        var body = ApplyPaneLayoutBody(code);
        Assert.Equal(1, Count(body, @"ContentFrame\.Margin\s*="));
        Assert.Equal(1, Count(body, @"PaneFooterHost\.Visibility\s*="));
        Assert.Equal(1, Count(body, @"Visibility\.Visible"));
        Assert.Equal(1, Count(body, @"Visibility\.Collapsed"));
        // The footer hides via its host's Visibility, never by nulling the
        // NavigationView.PaneFooter property itself.
        Assert.Equal(0, Count(code, @"Nav\.PaneFooter\s*="));
    }

    [Fact]
    public void Xaml_keeps_the_named_shell_elements_and_the_auto_pane_mode()
    {
        var xaml = Xaml();
        Assert.Equal(1, Count(xaml, @"x:Name=""Nav"""));
        Assert.Equal(1, Count(xaml, @"PaneDisplayMode=""Auto"""));
        Assert.Equal(1, Count(xaml, @"x:Name=""ContentFrame"""));
        Assert.Equal(1, Count(xaml, @"x:Name=""PaneFooterHost"""));
        Assert.Equal(1, Count(xaml, @"<NavigationView\.PaneFooter>"));
        Assert.Equal(1, Count(xaml, @"</NavigationView\.PaneFooter>"));
    }

    [Fact]
    public void Pane_footer_host_sits_inside_the_navigation_view_footer()
    {
        var xaml = Xaml();
        var open = xaml.IndexOf("<NavigationView.PaneFooter>", StringComparison.Ordinal);
        var host = xaml.IndexOf("x:Name=\"PaneFooterHost\"", StringComparison.Ordinal);
        var close = xaml.IndexOf("</NavigationView.PaneFooter>", StringComparison.Ordinal);
        Assert.True(open >= 0);
        Assert.True(host > open);
        Assert.True(close > host);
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

    static string Code() => File.ReadAllText(Path.Combine(AppDir(), "MainWindow.xaml.cs"));

    static string Xaml() => File.ReadAllText(Path.Combine(AppDir(), "MainWindow.xaml"));

    static int Count(string source, string pattern, RegexOptions options = RegexOptions.None)
        => Regex.Matches(source, pattern, options).Count;

    /// The body of ApplyPaneLayout() (up to its 4-space-indented closing brace).
    static string ApplyPaneLayoutBody(string code)
    {
        var match = Regex.Match(code,
            @"void\s+ApplyPaneLayout\s*\(\s*\)(?<body>.*?)\r?\n    \}",
            RegexOptions.Singleline);
        Assert.True(match.Success, "ApplyPaneLayout() body not found in MainWindow.xaml.cs");
        var body = match.Groups["body"].Value;
        Assert.False(string.IsNullOrWhiteSpace(body), "ApplyPaneLayout() body is empty");
        return body;
    }
}

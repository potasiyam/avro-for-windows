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

    // ---- footer hotkey hint (#107) ----------------------------------------

    [Fact]
    public void Footer_state_stores_the_mode_and_refreshes_the_hint()
    {
        var body = MethodBody(Code(),
            @"public\s+void\s+SetFooterState\s*\(\s*bool\?\s+banglaActive\s*\)");
        // The last known mode is stored so the hint can name the switch target,
        // and every state change re-formats the hint with it.
        Assert.Equal(1, Count(body, @"_banglaActive\s*=\s*banglaActive\s*;"));
        Assert.Equal(1, Count(body, @"RefreshFooterHint\(\);"));
    }

    [Fact]
    public void ApplyStrings_reformats_the_hint_and_state_for_the_language()
    {
        var body = MethodBody(Code(), @"void\s+ApplyStrings\s*\(\s*\)");
        Assert.Equal(1, Count(body, @"RefreshFooterHint\(\);"));
        Assert.Equal(1, Count(body, @"SetFooterState\s*\(\s*_banglaActive\s*\)"));
    }

    [Fact]
    public void Footer_hint_fields_initialize_from_the_persisted_mode()
    {
        var code = Code();
        // Both fields derive the startup state from the same #148 composed
        // truth (per-thread value, scalar fallback) - field initializers
        // cannot reference each other (CS0236).
        Assert.Equal(1, Count(code, @"bool\?\s+_banglaActive\s*=\s*Persist\.InputModeNow\(\)"));
        Assert.Equal(1, Count(code,
            @"_footerHint\s*=\s*global::AvroKeyboardConfig\.Core\.FooterHint\.For\(CurrentCombo\(\),\s*Persist\.InputModeNow\(\)\)"));
    }

    [Fact]
    public void Retired_footer_hint_apis_are_gone()
    {
        // The fixed-direction API and its format key must not survive anywhere
        // in the shell or the capture page (#107).
        var code = Code();
        Assert.Equal(0, Count(code, @"SetFooterHint"));
        Assert.Equal(0, Count(code, @"BuildFooterHint"));
        Assert.Equal(0, Count(code, @"footer_switches_fmt"));
        var lang = LangCode();
        Assert.Equal(0, Count(lang, @"SetFooterHint"));
        Assert.Equal(0, Count(lang, @"footer_switches_fmt"));
        Assert.Equal(1, Count(lang, @"RefreshFooterHint\(\)"));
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

    static string LangCode() => File.ReadAllText(Path.Combine(AppDir(), "Pages", "LanguagePage.xaml.cs"));

    static int Count(string source, string pattern, RegexOptions options = RegexOptions.None)
        => Regex.Matches(source, pattern, options).Count;

    /// The body of the method matched by signaturePattern (up to its
    /// 4-space-indented closing brace).
    static string MethodBody(string code, string signaturePattern)
    {
        var match = Regex.Match(code, signaturePattern + @"(?<body>.*?)\r?\n    \}",
            RegexOptions.Singleline);
        Assert.True(match.Success, $"Method body not found for: {signaturePattern}");
        var body = match.Groups["body"].Value;
        Assert.False(string.IsNullOrWhiteSpace(body), "Method body is empty");
        return body;
    }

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

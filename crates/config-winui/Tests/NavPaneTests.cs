using AvroKeyboardConfig.Core;
using Xunit;

namespace AvroKeyboardConfig.Core.Tests;

/// Issue #97: at a wide window the hamburger collapses the pane to the icon
/// rail while DisplayMode stays Expanded and only IsPaneOpen flips, so the
/// two-line PaneFooter must follow the open state too.
public class NavPaneTests
{
    [Theory]
    [InlineData(true, true)]   // wide, pane open: footer shown
    [InlineData(true, false)]  // wide, hamburger-collapsed to the rail: hidden
    [InlineData(false, true)]  // compact overlay pane open: hidden
    [InlineData(false, false)] // compact rail: hidden
    public void Footer_shows_only_for_an_expanded_open_pane(bool expanded, bool paneOpen)
        => Assert.Equal(expanded && paneOpen,
            NavPaneLayout.For(expanded ? NavPaneMode.Expanded : NavPaneMode.Compact, paneOpen).FooterVisible);

    [Fact]
    public void Minimal_mode_hides_the_footer_whether_the_pane_is_open_or_not()
    {
        Assert.False(NavPaneLayout.For(NavPaneMode.Minimal, paneOpen: true).FooterVisible);
        Assert.False(NavPaneLayout.For(NavPaneMode.Minimal, paneOpen: false).FooterVisible);
    }

    [Fact]
    public void Pane_open_state_does_not_change_the_minimal_content_inset()
    {
        // The Minimal-mode toggle button overlays the content top-left; the
        // frame stays inset below it whether the overlay pane is open or not.
        Assert.Equal(NavPaneLayout.MinimalTopInset, NavPaneLayout.For(NavPaneMode.Minimal, paneOpen: true).ContentTopInset);
        Assert.Equal(NavPaneLayout.MinimalTopInset, NavPaneLayout.For(NavPaneMode.Minimal, paneOpen: false).ContentTopInset);
    }

    [Fact]
    public void Non_minimal_modes_leave_the_content_uninset()
    {
        Assert.Equal(0, NavPaneLayout.For(NavPaneMode.Compact, paneOpen: true).ContentTopInset);
        Assert.Equal(0, NavPaneLayout.For(NavPaneMode.Expanded, paneOpen: true).ContentTopInset);
        Assert.Equal(0, NavPaneLayout.For(NavPaneMode.Expanded, paneOpen: false).ContentTopInset);
    }
}

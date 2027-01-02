using Xunit;

namespace AvroKeyboardConfig.Core.Tests;

/// Issue #166: returning to the cached Typing page broke the SettingsExpander
/// sections. These pin the recovery rules; the page wiring is scanned in
/// TypingPageWiringTests, and the visual round trip itself needs UI
/// Automation in an interactive run.
public class PageReturnLayoutTests
{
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
}

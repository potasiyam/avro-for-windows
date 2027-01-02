using Xunit;

namespace AvroKeyboardConfig.Core.Tests;

/// Issue #166: returning to the cached Typing page broke the SettingsExpander
/// sections. These pin the recovery rules; the page wiring is scanned in
/// TypingPageWiringTests, and the visual round trip itself needs UI
/// Automation in an interactive run.
public class PageReturnLayoutTests
{
    /// The first visit lays out normally; only a cached re-entry recovers.
    /// Pinned here because the wiring test only matches the call's source text.
    [Fact]
    public void Recovery_runs_only_on_a_re_entry()
    {
        Assert.False(PageReturnLayout.NeedsRecovery(false));
        Assert.True(PageReturnLayout.NeedsRecovery(true));
    }

    [Fact]
    public void Expanded_section_is_collapsed_then_re_expanded()
        => Assert.Equal([false, true], PageReturnLayout.ExpandedStateSequence(true));

    [Fact]
    public void Collapsed_section_is_left_alone()
        => Assert.Empty(PageReturnLayout.ExpandedStateSequence(false));
}

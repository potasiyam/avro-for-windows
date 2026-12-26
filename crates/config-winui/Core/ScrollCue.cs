namespace AvroKeyboardConfig.Core;

/// Below-fold cue geometry (issue #111). A page ScrollViewer that can still
/// scroll down cuts its last row at the viewport edge, so the row's text
/// reads as a 1-9 px sliver in UI Automation (the bounding rect is clipped,
/// the layout is fine). The cue is a decorative fade band over the bottom
/// edge, visible exactly while more content lies below. Pure so the
/// visibility rule unit-tests without a XAML tree.
public static class ScrollCue
{
    /// Height of the fade band drawn over the bottom edge of a page.
    public const double BandHeight = 48;

    /// True while the page scrolls AND is not at its end. The 1 px epsilon
    /// guards the borderline no-scroll case (a fractional extent remainder
    /// is not "more below"); same rule as Home's #110 fade.
    public static bool ShouldShow(double scrollableHeight, double verticalOffset)
        => scrollableHeight > 1 && verticalOffset < scrollableHeight - 1;
}

using AvroKeyboardConfig.Core;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace AvroKeyboardConfig.Controls;

/// Attaches the below-fold fade to a page ScrollViewer (issue #111, the
/// shared form of Home's #110 cue). The band is a decorative sibling of the
/// ScrollViewer - never a child of the page column, whose entrance stagger
/// would animate it - and never hit-testable.
public static class FoldCue
{
    /// Show or hide the band from the ScrollViewer's current scroll metrics.
    /// Call on ViewChanged, on resize, and whenever the page's content
    /// height can change (string swap, list rebuild).
    public static void Update(ScrollViewer scroll, UIElement band) =>
        band.Visibility = ScrollCue.ShouldShow(scroll.ScrollableHeight, scroll.VerticalOffset)
            ? Visibility.Visible
            : Visibility.Collapsed;
}

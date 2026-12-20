namespace AvroKeyboardConfig.Core;

/// The NavigationView display modes the shell cares about, mirrored from
/// WinUI so the layout decision stays testable without a XAML tree.
public enum NavPaneMode
{
    Minimal,
    Compact,
    Expanded,
}

/// Shell geometry derived from the pane's display mode and open state.
public readonly record struct NavPaneLayout(bool FooterVisible, double ContentTopInset)
{
    /// Height of the built-in pane-toggle button that overlays the content's
    /// top-left in Minimal mode.
    public const double MinimalTopInset = 44;

    /// The two-line pane footer fits only an expanded pane that is OPEN: at
    /// wide widths the hamburger collapses to the 48px icon rail while
    /// DisplayMode stays Expanded and only IsPaneOpen flips (issue #97).
    /// Minimal mode overlays the toggle button on the content, so the frame
    /// is inset below it regardless of the pane's open state.
    public static NavPaneLayout For(NavPaneMode mode, bool paneOpen) => new(
        FooterVisible: mode == NavPaneMode.Expanded && paneOpen,
        ContentTopInset: mode == NavPaneMode.Minimal ? MinimalTopInset : 0);
}

namespace AvroKeyboardConfig.Core;

/// Issue #166: a page cached with NavigationCacheMode re-enters the tree
/// without the first-load measure pass, so a SettingsExpander whose expanded
/// visual state is already active never re-runs its expand storyboard - the
/// content can stay measured at its pre-unload (zero) height and the next
/// section is arranged on top of it. The page's recovery is a deferred pass
/// that forces layout and re-applies the expanded state; these rules decide
/// when it runs and which sections it touches. Pure so they unit-test
/// without a XAML tree (the ScrollCue pattern).
public static class PageReturnLayout
{
    /// The first visit lays out normally (the ItemsHeader workaround covers
    /// it). Every later visit to the same cached instance is a re-entry that
    /// needs the deferred recovery pass.
    public static bool NeedsRecovery(bool shownBefore) => shownBefore;

    /// The IsExpanded writes that re-run an expander's expand storyboard:
    /// collapse, settle, expand. Empty for a section the user left collapsed
    /// - re-expanding it would resurrect state the user chose to drop.
    public static bool[] ExpandedStateSequence(bool isExpanded) =>
        isExpanded ? [false, true] : [];
}

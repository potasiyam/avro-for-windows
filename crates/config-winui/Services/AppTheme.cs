using AvroKeyboardConfig.Core;
using Microsoft.UI.Xaml;

namespace AvroKeyboardConfig.Services;

/// Session-local theme (mirrors shell.rs ThemeMode): the combo on Home sets
/// this; nothing is persisted — the next launch follows the OS again.
public enum ThemeMode { System, Dark, Light }

public static class AppTheme
{
    /// Apply a theme mode to the window root. System resolves through the
    /// registry read (persist.rs::apps_use_light_theme twin), like GPUI does.
    public static void Apply(FrameworkElement root, ThemeMode mode)
    {
        root.RequestedTheme = mode switch
        {
            ThemeMode.Dark => ElementTheme.Dark,
            ThemeMode.Light => ElementTheme.Light,
            _ => Persist.AppsUseLightTheme() ? ElementTheme.Light : ElementTheme.Dark,
        };
    }
}

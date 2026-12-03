using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;

namespace AvroKeyboardConfig.Services;

/// Gating helper: dim the element and disable every Control in its subtree
/// (the GPUI app's 0.45-opacity gating, mirrored). Works for Panels AND
/// SettingsCards — FrameworkElement covers both.
public static class Ui
{
    public static void Gate(FrameworkElement element, bool on)
    {
        element.Opacity = on ? 1.0 : 0.45;
        SetEnabled(element, on);
    }

    static void SetEnabled(DependencyObject root, bool on)
    {
        int count = VisualTreeHelper.GetChildrenCount(root);
        for (int i = 0; i < count; i++)
        {
            var child = VisualTreeHelper.GetChild(root, i);
            if (child is Control c)
                c.IsEnabled = on;
            SetEnabled(child, on);
        }
    }

    /// Responsive page sizing, driven from the page ScrollViewer's SizeChanged
    /// (in code: AdaptiveTrigger never fires for pages hosted in this app's
    /// Frame). Below the 1000px cap the column stretches to the viewport (also
    /// handling the vertical scrollbar inset); above it the column gets an
    /// explicit 1000px width, left-aligned like the real Settings app (a
    /// Stretch child capped by MaxWidth gets CENTERED by WinUI).
    public static void PageSizing(
        Microsoft.UI.Xaml.Controls.ScrollViewer host,
        StackPanel column,
        Windows.Foundation.Size size,
        Action<bool>? onNarrow = null)
    {
        bool narrow = size.Width < 640;
        column.Padding = narrow
            ? new Thickness(16, 16, 16, 24)
            : new Thickness(44, 32, 44, 48);
        if (size.Width > 1000)
        {
            column.HorizontalAlignment = HorizontalAlignment.Left;
            column.Width = 1000;
        }
        else
        {
            column.HorizontalAlignment = HorizontalAlignment.Stretch;
            column.Width = double.NaN;
        }
        onNarrow?.Invoke(narrow);
    }
}

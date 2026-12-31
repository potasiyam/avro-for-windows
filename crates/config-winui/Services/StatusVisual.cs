using AvroKeyboardConfig.Core;
using Microsoft.UI.Xaml.Media;
using Windows.UI;

namespace AvroKeyboardConfig.Services;

/// One source for how a probe status looks - glyph, brush and short label.
/// Previously GlyphFor/BrushFor were copy-pasted per page and had already
/// drifted (Home rendered Warn grey, Troubleshoot amber); a single map makes a new
/// status impossible to render differently on two surfaces. Fixed colors by
/// design: code-side theme-brush lookup does not resolve ThemeDictionaries.
public static class StatusVisual
{
    public static string GlyphFor(Health.Status s) => s switch
    {
        Health.Status.Ok => "\uE73E",
        Health.Status.Fail => "\uE711",
        Health.Status.Unknown => "\uE946", // info: "not run / can't tell", not a fault
        _ => "\uE7BA",
    };

    public static Brush BrushFor(Health.Status s) => new SolidColorBrush(s switch
    {
        Health.Status.Ok => Color.FromArgb(0xFF, 0x0F, 0x7B, 0x0F),
        Health.Status.Warn => Color.FromArgb(0xFF, 0x9A, 0x6D, 0x00),
        Health.Status.Fail => Color.FromArgb(0xFF, 0xC4, 0x2B, 0x1C),
        _ => Color.FromArgb(0xFF, 0x8A, 0x8A, 0x8A),
    });

    public static string LabelFor(Health.Status s) => s switch
    {
        Health.Status.Ok => Strings.S("troubleshoot_status_ok"),
        Health.Status.Warn => Strings.S("troubleshoot_status_warn"),
        Health.Status.Fail => Strings.S("troubleshoot_status_fail"),
        _ => Strings.S("troubleshoot_status_unknown"),
    };
}

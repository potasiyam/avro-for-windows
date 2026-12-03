using AvroKeyboardConfig.Core;
using AvroKeyboardConfig.Services;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace AvroKeyboardConfig.Pages;

/// Shared page base: responsive sizing (Ui.PageSizing — AdaptiveTrigger never
/// fires for pages hosted in this app's Frame) and the live en↔bn string swap.
/// Concrete: the .xaml files root on <local:SettingsPage> so the XAML-generated
/// partial inherits the same base. Subclasses call WireShell AFTER
/// InitializeComponent (the x:Name'd controls only exist then).
public partial class SettingsPage : Page
{
    /// Guards instant-apply handlers while a LoadFromState writes controls.
    /// (Not "Loading" — that name is FrameworkElement's event.)
    protected bool IsLoading { get; set; } = true;

    protected void WireShell(ScrollViewer scroll, StackPanel column, Action<bool>? onNarrow = null)
    {
        scroll.SizeChanged += (_, e) => Ui.PageSizing(scroll, column, e.NewSize, onNarrow);
        Strings.LangChanged += () => DispatcherQueue.TryEnqueue(ApplyStrings);
        Controls.Entrance.Stagger(column);
    }

    protected virtual void ApplyStrings() { }
}

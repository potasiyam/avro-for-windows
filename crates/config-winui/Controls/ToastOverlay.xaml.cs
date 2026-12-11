using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace AvroKeyboardConfig.Controls;

public sealed partial class ToastOverlay : UserControl
{
    DispatcherQueueTimer? _timer;

    public ToastOverlay()
    {
        InitializeComponent();
        IsHitTestVisible = false;
        Bar.Closed += (_, _) => IsHitTestVisible = false;
    }

    public void ShowSuccess(string message)
    {
        Show(InfoBarSeverity.Success, message, autoDismiss: true);
    }

    public void ShowOk(string message) => ShowSuccess(message);

    public void ShowError(string message)
    {
        Show(InfoBarSeverity.Error, message, autoDismiss: false);
    }

    void Show(InfoBarSeverity severity, string message, bool autoDismiss)
    {
        DispatcherQueue.TryEnqueue(() =>
        {
            _timer?.Stop();
            Bar.Severity = severity;
            BarMessage.Text = message;
            Bar.IsClosable = !autoDismiss;
            Bar.IsOpen = true;
            IsHitTestVisible = !autoDismiss;
            if (autoDismiss)
            {
                _timer = DispatcherQueue.CreateTimer();
                _timer.Interval = TimeSpan.FromSeconds(1.7);
                _timer.Tick += (_, _) =>
                {
                    _timer.Stop();
                    Bar.IsOpen = false;
                };
                _timer.Start();
            }
        });
    }
}

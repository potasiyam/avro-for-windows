using AvroKeyboardConfig.Core;
using AvroKeyboardConfig.Services;
using Microsoft.UI.Xaml;
using System.Runtime.InteropServices;
using System.Threading;

namespace AvroKeyboardConfig;

public partial class App : Application
{
    [DllImport("user32.dll")]
    private static extern bool SetProcessDpiAwarenessContext(IntPtr value);
    [DllImport("user32.dll")]
    private static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")]
    private static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);
    [DllImport("user32.dll")]
    private static extern bool IsIconic(IntPtr hWnd);
    const int SW_RESTORE = 9;

    /// Process-lifetime holds for the single-instance pair (#65) — static:
    /// a garbage-collected owned Mutex would release the OS object and let
    /// a duplicate launch win the next race.
    static Mutex? _singleInstanceMutex;
    static EventWaitHandle? _showEvent;
    static bool _runtimeNotified;

    public static MainWindow? Main { get; private set; }

    public App()
    {
        InitializeComponent();
        // Diagnostics are opt-in (release gate #66): the SAME HKCU
        // DebugLogging value the DLL and host read. Off (the default) keeps
        // the sink silent; the handlers below still surface a fatal error.
        // An unreadable hive must not be fatal: the sink just stays off.
        try { DebugLog.Configure(Persist.LoadDebugLogging()); } catch { }
        UnhandledException += (s, e) =>
        {
            var policy = ExceptionPolicy.Decide(DebugLog.Enabled, startup: Main is null, canContinue: true, alreadyNotified: _runtimeNotified);
            if (policy.Log) Log($"UnhandledException: {e.Message}\n{e.Exception}");
            if (policy.Notify)
            {
                NotifyFatal();
                // One runtime dialog per session; the flag is irrelevant when
                // the process is about to exit.
                _runtimeNotified |= policy.Continue;
            }
            // Take ownership: a handled exception must not take the process
            // down silently just because there is no log to look at.
            e.Handled = true;
            if (!policy.Continue) Environment.Exit(1); // startup: no window to keep
        };
        AppDomain.CurrentDomain.UnhandledException += (s, e) =>
        {
            // This event cannot stop termination - notify, then let it go.
            var policy = ExceptionPolicy.Decide(DebugLog.Enabled, startup: Main is null, canContinue: false);
            if (policy.Log) Log($"AppDomain: {e.ExceptionObject}");
            if (policy.Notify) NotifyFatal();
        };
        TaskScheduler.UnobservedTaskException += (s, e) =>
        {
            Log($"Unobserved: {e.Exception}");
            e.SetObserved(); // a background fault must not escalate
        };
    }

    /// Last-resort user-visible error for when the log is off (nothing else
    /// records it) or the failure is fatal to startup. Win32 MessageBox, not a
    /// WinUI ContentDialog: this can run before any window exists.
    static void NotifyFatal()
    {
        try
        {
            Win32Dialog.ShowError(Strings.S("fatal_error_title"), Strings.S("fatal_error_body"));
        }
        catch
        {
            // The prompt IS the fallback - if even it fails, the process
            // still ends the way it would have without the handler.
        }
    }

    // Capped sink (gate #66 criterion 3): truncate-on-open past 1 MB - the
    // shared Core helper, same policy as the Rust sinks.
    static void Log(string text) => DebugLog.Append(text);

    protected override void OnLaunched(LaunchActivatedEventArgs args)
    {
        // DPI: the manifest declares PerMonitorV2 but the process still starts
        // unaware (fuzzy bitmap stretch), so set PMv2 explicitly before the
        // first HWND exists (failure = already set another way). The
        // manifest+runtime pairing is deliberate — don't "fix" either side alone.
        try
        {
            _ = SetProcessDpiAwarenessContext(new IntPtr(-4)); // PER_MONITOR_AWARE_V2
        }
        catch { /* best effort */ }

        // UI sounds off: the per-control toggle/button sounds read as overdone
        // in this app. WinUI only exposes On/Auto/Off process-wide, so Off is
        // the only setting that is reliably quiet.
        ElementSoundPlayer.State = ElementSoundPlayerState.Off;

        // Backend verification mode: exercise the registry/user.dict paths and
        // exit without showing a window.
        if (Environment.GetCommandLineArgs().Contains("--selftest", StringComparer.OrdinalIgnoreCase))
        {
            string log = SelfTest.Run();
            File.WriteAllText(
                Path.Combine(Path.GetTempPath(), "avro_cs_selftest.log"), log);
            Environment.Exit(0);
        }

        // Single instance (#65): the tray's Settings menu (and our own second
        // launch) must reveal THIS process's window, never spawn a duplicate.
        // Loser signals the show event and exits before any window exists.
        // The guard sits AFTER the --selftest branch so that mode stays
        // reachable for parallel QA runs.
        _singleInstanceMutex = SingleInstance.TryAcquire(out bool createdNew);
        if (_singleInstanceMutex is null)
        {
            SingleInstance.SignalShow();
            Log("single-instance: settings window already open — signaled show, exiting");
            Environment.Exit(0);
        }
        // Holder rule: this process must hold the show event for its whole
        // lifetime or a host signal dies with the signaler's transient handle.
        _showEvent = SingleInstance.HoldShowEvent();

        Main = new MainWindow();
        // --page=<tag>: land on a specific page (UAT/screenshot twin of the
        // GPUI app's launch flag).
        var pageArg = Environment.GetCommandLineArgs()
            .FirstOrDefault(a => a.StartsWith("--page=", StringComparison.OrdinalIgnoreCase));
        if (pageArg is { Length: > 8 })
            Main.Navigate(pageArg["--page=".Length..].Trim().ToLowerInvariant());
        // --theme=light|dark: force the session theme (screenshot/UAT aid;
        // same aid as the GPUI app's --dark).
        var themeArg = Environment.GetCommandLineArgs()
            .FirstOrDefault(a => a.StartsWith("--theme=", StringComparison.OrdinalIgnoreCase));
        if (themeArg is { Length: > 8 })
            Main.ApplyTheme(themeArg["--theme=".Length..].Trim().Equals("light", StringComparison.OrdinalIgnoreCase)
                ? ThemeMode.Light
                : ThemeMode.Dark);
        Main.Activate();
        StartShowSignalWatch();
    }

    /// Watch the held show event off the UI thread: the host (tray Settings
    /// menu, second host launch) and our own second instance signal it to
    /// reveal the EXISTING window (#65). Runs for the process lifetime
    /// (background thread); each signal is consumed here — this is the
    /// event's ONLY consumer, so no reset can swallow another observer.
    void StartShowSignalWatch()
    {
        if (Main is null || _showEvent is null) return;
        var dispatcher = Main.DispatcherQueue;
        var watcher = new Thread(() =>
        {
            while (_showEvent.WaitOne())
            {
                _showEvent.Reset();
                if (!dispatcher.TryEnqueue(RevealExistingWindow))
                    Log("show-signal: dispatcher enqueue failed");
            }
        })
        { IsBackground = true };
        watcher.Start();
    }

    /// Restore-if-minimized, then foreground the existing settings window.
    static void RevealExistingWindow()
    {
        try
        {
            if (Main is not MainWindow wnd) return;
            var hwnd = WinRT.Interop.WindowNative.GetWindowHandle(wnd);
            if (IsIconic(hwnd)) _ = ShowWindow(hwnd, SW_RESTORE);
            // WinUI activation semantics first, then the Win32 foreground
            // call — Activate() alone does not steal foreground from the
            // app the user was just in (the tray click landed on the host).
            wnd.Activate();
            _ = SetForegroundWindow(hwnd);
        }
        catch (Exception ex)
        {
            Log($"RevealExistingWindow: {ex.Message}");
        }
    }
}

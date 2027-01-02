using AvroKeyboardConfig.Core;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Windows.ApplicationModel.DataTransfer;

namespace AvroKeyboardConfig.Pages;

/// Troubleshoot page: every install/runtime check with an explicit status, the
/// repair actions the Home page used to carry, and the typing self-test -
/// the only row that can prove Bangla actually composes. The single owner
/// of check rows: Home shows just the summary hero and links here.
public sealed partial class TroubleshootPage : Page
{
    /// Last typing self-test row; kept across reprobes so it does not
    /// vanish when the other rows refresh. Rebuilt from scratch on a
    /// language change - its text was resolved in the old language.
    TroubleshootRow? _typingRow;

    /// Static LangChanged subscription, released on Unloaded (AboutPage
    /// pattern: an uncached page must not leak one handler per visit).
    readonly Action _onLangChanged;

    /// The probe sleeps seconds by design; a second click while it runs
    /// would launch a second scratch Notepad.
    bool _typingBusy;

    public TroubleshootPage()
    {
        InitializeComponent();
        _typingRow = TypingRow(Health.Status.Unknown, Strings.S("troubleshoot_typing_not_run"));
        ApplyStrings();
        _onLangChanged = () => DispatcherQueue.TryEnqueue(() =>
        {
            _typingRow = TypingRow(Health.Status.Unknown, Strings.S("troubleshoot_typing_not_run"));
            ApplyStrings();
        });
        // This page is NOT cached: every visit builds a new instance, so the
        // static subscription must be released on Unloaded or it keeps this
        // page and its XAML tree alive forever (the AboutPage pattern).
        Loaded += (_, _) =>
        {
            Strings.LangChanged -= _onLangChanged;
            Strings.LangChanged += _onLangChanged;
        };
        Unloaded += (_, _) => Strings.LangChanged -= _onLangChanged;
    }

    /// The typing row always carries its own verb - the same "Test typing"
    /// action, in the row it belongs to.
    static TroubleshootRow TypingRow(Health.Status status, string detail) =>
        new("typing", Strings.S("troubleshoot_row_typing"), status, detail,
            Strings.S("troubleshoot_test_typing"));

    /// Static visibility helper for x:Bind (skill: prefer these over
    /// converters).
    public static Visibility HasAction(string? label) =>
        string.IsNullOrEmpty(label) ? Visibility.Collapsed : Visibility.Visible;

    void ApplyStrings()
    {
        PageTitle.Text = Strings.S("nav_troubleshoot");
        PageSub.Text = Strings.S("troubleshoot_subtitle");
        CopyReportBtn.Content = Strings.S("troubleshoot_copy_report");
        FooterText.Text = Strings.S("troubleshoot_footer");
        AutomationProperties.SetName(CopyReportBtn, Strings.S("troubleshoot_copy_report"));
        Reprobe();
    }

    List<TroubleshootRow> CurrentRows => (RowsControl.ItemsSource as IEnumerable<TroubleshootRow> ?? []).ToList();

    void Reprobe()
    {
        try
        {
            var rows = TroubleshootChecks.RunAll(Persist.LoadLocaleTag());
            if (_typingRow is not null)
                rows.Insert(0, _typingRow);
            RowsControl.ItemsSource = rows;

            var fails = rows.Count(r => r.Status == Health.Status.Fail);
            var warns = rows.Count(r => r.Status == Health.Status.Warn);
            Summary.IsOpen = fails + warns > 0;
            if (Summary.IsOpen)
            {
                // The template is chosen by the count that is substituted into it.
                var count = fails + warns;
                Summary.Severity = fails > 0 ? InfoBarSeverity.Error : InfoBarSeverity.Warning;
                Summary.Title = string.Format(
                    Strings.S(count == 1 ? "health_fail_one_fmt" : "health_fail_many_fmt"),
                    Strings.Current.Digits(count.ToString()));
                Summary.Message = Strings.S("health_fail_sub");
            }
        }
        catch (Exception ex)
        {
            // A probe must never take the whole page down: an exception
            // escaping the page constructor surfaces through UIA as an opaque
            // E_POINTER and the user loses the check rows, the typing
            // self-test and Copy report in one go.
            DebugLog.Append($"Reprobe failed: {ex}", "troubleshoot");
            // Keep the typing row and show the failure as an Unknown row;
            // a stale Summary must not stay open over the new list.
            Summary.IsOpen = false;
            RowsControl.ItemsSource = TroubleshootChecks.FailureRows(ex, _typingRow);
        }
    }

    // ---- typing self-test ------------------------------------------------------

    /// Localized sentence for a NotApplicable reason code.
    static string ReasonText(string reason) => string.Format(Strings.S("troubleshoot_na_fmt"), reason switch
    {
        "no_bangla_hkl" => Strings.S("troubleshoot_na_no_bangla_hkl"),
        "no_notepad" => Strings.S("troubleshoot_na_no_notepad"),
        "notepad_running" => Strings.S("troubleshoot_na_notepad_running"),
        "foreground_refused" => Strings.S("troubleshoot_na_foreground_refused"),
        "hkl_not_taken" => Strings.S("troubleshoot_na_hkl_not_taken"),
        "post_refused" => Strings.S("troubleshoot_na_post_refused"),
        "english_mode" => Strings.S("troubleshoot_na_english_mode"),
        _ => reason,
    });

    /// Async on purpose: the probe sleeps seconds by design; blocking the UI
    /// thread would freeze the page. Guarded against a second click while it
    /// runs (that would launch a second scratch Notepad).
    async void RunTypingTest()
    {
        if (_typingBusy) return;
        _typingBusy = true;
        try
        {
            var outcome = await Task.Run(TypingSelfTest.Run);
            _typingRow = outcome.Result switch
            {
                TypingSelfTest.Result.Pass => TypingRow(Health.Status.Ok,
                    string.Format(Strings.S("troubleshoot_typing_pass_fmt"), TypingSelfTest.Expected)),
                TypingSelfTest.Result.Fail => TypingRow(Health.Status.Fail,
                    outcome.Reason switch
                    {
                        "tip_not_composing" => string.Format(
                            Strings.S("troubleshoot_typing_fail_compose_fmt"),
                            string.IsNullOrEmpty(outcome.ReadBack) ? "-" : outcome.ReadBack),
                        "avro_activate_failed" =>
                            Strings.S("troubleshoot_typing_fail_profile"),
                        _ => string.Format(Strings.S("troubleshoot_typing_fail_fmt"),
                            string.IsNullOrEmpty(outcome.ReadBack) ? "-" : outcome.ReadBack),
                    }),
                _ => TypingRow(Health.Status.Unknown, ReasonText(outcome.Reason)),
            };
            Reprobe();
        }
        catch (Exception ex)
        {
            // async void: an escaping exception would take the whole app down.
            _typingRow = TypingRow(Health.Status.Fail,
                string.Format(Strings.S("troubleshoot_typing_error_fmt"), ex.Message));
            Reprobe();
        }
        finally
        {
            _typingBusy = false;
        }
    }

    // ---- row actions (moved from the Home page) --------------------------------

    async void RowAction_Click(object sender, RoutedEventArgs e)
    {
        if ((sender as Button)?.Tag is not string key) return;
        var row = CurrentRows.FirstOrDefault(r => r.Key == key);
        if (row is null) return;
        switch (key)
        {
            case "typing":
                RunTypingTest();
                break;
            case "registration" when row.Status == Health.Status.Fail:
                // The repair target is the DLL beside this app, not the
                // (possibly missing) registered path - and a valid HKCU
                // registration reads Ok, so no repair is offered for it.
                var package = new DataPackage();
                package.SetText(Health.RepairCommand());
                Clipboard.SetContent(package);
                App.Main?.Toast.ShowOk(Strings.S("msg_repair_copied"));
                break;
            case "input_list" when row.Status == Health.Status.Fail:
                if (TipInterop.EnsureTipEnabled(Persist.LoadLocaleTag()))
                {
                    App.Main?.Toast.ShowOk(Strings.S("repair_added"));
                    Reprobe();
                }
                else
                {
                    App.Main?.Toast.ShowError(Strings.S("msg_repair_failed"));
                }
                break;
            case "dictionary" when row.Status == Health.Status.Ok:
                if (File.Exists(row.Detail))
                    System.Diagnostics.Process.Start("explorer.exe", $"/select,\"{row.Detail}\"");
                break;
            case "user_dict" when row.Status == Health.Status.Fail:
                System.Diagnostics.Process.Start("explorer.exe",
                    $"/select,\"{UserDict.DefaultPath}\"");
                break;
            case "host" when row.Status == Health.Status.Fail:
                StartHost();
                await Task.Delay(1500);
                Reprobe();
                break;
            case "legacy" when row.Status == Health.Status.Warn:
                if (!CloseLegacy())
                    App.Main?.Toast.ShowError(Strings.S("msg_close_legacy_failed"));
                await Task.Delay(1500);
                Reprobe();
                break;
            case "other_locale" when row.Status == Health.Status.Warn:
                // TSF enable/disable for ONE profile - the Settings-app API -
                // then the registry half, so the row's own detector agrees.
                var other = TroubleshootChecks.OtherTag(Persist.LoadLocaleTag());
                if (SwitchInterop.SetProfileEnabled(SwitchInterop.BanglaLangidFor(other), false)
                    && InputListCleanup.RemoveForTag(other))
                {
                    App.Main?.Toast.ShowOk(Strings.S("msg_repair_removed"));
                    Reprobe();
                }
                else
                {
                    App.Main?.Toast.ShowError(Strings.S("msg_repair_failed"));
                }
                break;
            case "active" when row.ActionLabel is not null:
                if (SwitchInterop.SwitchToBangla())
                    App.Main?.Toast.ShowOk(Strings.S("msg_bangla_active"));
                else
                    App.Main?.Toast.ShowError(Strings.S("msg_bangla_activate_failed"));
                Reprobe();
                break;
            case "hotkey":
                App.Main?.Navigate("language");
                break;
            case "version":
                RestartHost();
                await Task.Delay(2000);
                Reprobe();
                break;
        }
    }

    /// Start the tray host from the installed folder (beside the TIP DLL) so
    /// the engine has its process back. No wait: the row re-probes.
    static void StartHost()
    {
        var dir = Path.GetDirectoryName(Health.TipDllPath(AppContext.BaseDirectory));
        var exe = dir is null ? null : Path.Combine(dir, "AvroKeyboardHost.exe");
        if (exe is not null && File.Exists(exe))
            System.Diagnostics.Process.Start(exe);
    }

    /// Ask the legacy Avro 5.6 engine to close - gracefully, it owns hooks.
    /// CloseMainWindow is false for a windowless tray engine; the caller
    /// tells the user instead of silently doing nothing.
    static bool CloseLegacy()
    {
        var closed = false;
        foreach (var p in System.Diagnostics.Process.GetProcessesByName("AvroKeyboard"))
        {
            closed |= p.CloseMainWindow();
            p.Dispose();
        }
        return closed;
    }

    /// Graceful host restart: close (it owns the tray), then start the
    /// installed exe. A host that ignores WM_CLOSE is killed - a restart the
    /// user asked for, not a background kill.
    static void RestartHost()
    {
        foreach (var p in System.Diagnostics.Process.GetProcessesByName("AvroKeyboardHost"))
        {
            if (!p.CloseMainWindow())
                try { p.Kill(); } catch { /* already gone */ }
            p.Dispose();
        }
        Thread.Sleep(1200);
        StartHost();
    }

    // ---- report ----------------------------------------------------------------

    void CopyReport_Click(object sender, RoutedEventArgs e)
    {
        var package = new DataPackage();
        package.SetText(TroubleshootChecks.Report(CurrentRows));
        Clipboard.SetContent(package);
        App.Main?.Toast.ShowOk(Strings.S("troubleshoot_report_copied"));
    }
}

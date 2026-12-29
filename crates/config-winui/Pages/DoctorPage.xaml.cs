using AvroKeyboardConfig.Core;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Windows.ApplicationModel.DataTransfer;

namespace AvroKeyboardConfig.Pages;

/// Doctor page: every install/runtime check with an explicit status, the
/// repair actions the Home page used to carry, and the typing self-test -
/// the only row that can prove Bangla actually composes. The single owner
/// of check rows: Home shows just the summary hero and links here.
public sealed partial class DoctorPage : Page
{
    /// Last typing self-test row; kept across reprobes so it does not
    /// vanish when the other rows refresh. Rebuilt from scratch on a
    /// language change - its text was resolved in the old language.
    DoctorRow? _typingRow;

    public DoctorPage()
    {
        InitializeComponent();
        _typingRow = new DoctorRow("typing", Strings.S("doctor_row_typing"),
            Health.Status.Unknown, Strings.S("doctor_typing_not_run"));
        ApplyStrings();
        Strings.LangChanged += () => DispatcherQueue.TryEnqueue(() =>
        {
            _typingRow = new DoctorRow("typing", Strings.S("doctor_row_typing"),
                Health.Status.Unknown, Strings.S("doctor_typing_not_run"));
            ApplyStrings();
        });
    }

    /// Static visibility helper for x:Bind (skill: prefer these over
    /// converters).
    public static Visibility HasAction(string? label) =>
        string.IsNullOrEmpty(label) ? Visibility.Collapsed : Visibility.Visible;

    void ApplyStrings()
    {
        PageTitle.Text = Strings.S("nav_doctor");
        PageSub.Text = Strings.S("doctor_subtitle");
        TestTypingBtn.Content = Strings.S("doctor_test_typing");
        CopyReportBtn.Content = Strings.S("doctor_copy_report");
        FooterText.Text = Strings.S("doctor_footer");
        AutomationProperties.SetName(TestTypingBtn, Strings.S("doctor_test_typing"));
        AutomationProperties.SetName(CopyReportBtn, Strings.S("doctor_copy_report"));
        Reprobe();
    }

    List<DoctorRow> CurrentRows => (RowsControl.ItemsSource as IEnumerable<DoctorRow> ?? []).ToList();

    void Reprobe()
    {
        var rows = DoctorChecks.RunAll(Persist.LoadLocaleTag());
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

    // ---- typing self-test ------------------------------------------------------

    /// Localized sentence for a NotApplicable reason code.
    static string ReasonText(string reason) => string.Format(Strings.S("doctor_na_fmt"), reason switch
    {
        "no_bangla_hkl" => Strings.S("doctor_na_no_bangla_hkl"),
        "no_notepad" => Strings.S("doctor_na_no_notepad"),
        "notepad_running" => Strings.S("doctor_na_notepad_running"),
        "foreground_refused" => Strings.S("doctor_na_foreground_refused"),
        "hkl_not_taken" => Strings.S("doctor_na_hkl_not_taken"),
        "post_refused" => Strings.S("doctor_na_post_refused"),
        "english_mode" => Strings.S("doctor_na_english_mode"),
        _ => reason,
    });

    /// Async on purpose: the probe sleeps seconds by design; blocking the UI
    /// thread would freeze the page and the disabled button would never paint.
    async void TestTyping_Click(object sender, RoutedEventArgs e)
    {
        TestTypingBtn.IsEnabled = false;
        await Task.Yield();
        try
        {
            var outcome = await Task.Run(TypingSelfTest.Run);
            _typingRow = outcome.Result switch
            {
                TypingSelfTest.Result.Pass => new DoctorRow(
                    "typing", Strings.S("doctor_row_typing"), Health.Status.Ok,
                    string.Format(Strings.S("doctor_typing_pass_fmt"), TypingSelfTest.Expected)),
                TypingSelfTest.Result.Fail => new DoctorRow(
                    "typing", Strings.S("doctor_row_typing"), Health.Status.Fail,
                    string.Format(Strings.S("doctor_typing_fail_fmt"),
                        string.IsNullOrEmpty(outcome.ReadBack) ? "-" : outcome.ReadBack)),
                _ => new DoctorRow(
                    "typing", Strings.S("doctor_row_typing"), Health.Status.Unknown,
                    ReasonText(outcome.Reason)),
            };
            Reprobe();
        }
        catch (Exception ex)
        {
            // async void: an escaping exception would take the whole app down.
            _typingRow = new DoctorRow("typing", Strings.S("doctor_row_typing"),
                Health.Status.Fail, string.Format(Strings.S("doctor_typing_error_fmt"), ex.Message));
            Reprobe();
        }
        finally
        {
            TestTypingBtn.IsEnabled = true;
        }
    }

    // ---- row actions (moved from the Home page) --------------------------------

    void RowAction_Click(object sender, RoutedEventArgs e)
    {
        if ((sender as Button)?.Tag is not string key) return;
        var row = CurrentRows.FirstOrDefault(r => r.Key == key);
        if (row is null) return;
        switch (key)
        {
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
                break;
            case "legacy" when row.Status == Health.Status.Warn:
                CloseLegacy();
                break;
            case "other_locale" when row.Status == Health.Status.Warn:
                // TSF enable/disable for ONE profile - the Settings-app API
                // (the Rust self-heal uses the same call on uninstall).
                var other = DoctorChecks.OtherTag(Persist.LoadLocaleTag());
                var langid = other == "bn-IN" ? (ushort)0x0445 : (ushort)0x0845;
                if (SwitchInterop.SetProfileEnabled(langid, false))
                {
                    App.Main?.Toast.ShowOk(Strings.S("repair_added"));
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
    static void CloseLegacy()
    {
        foreach (var p in System.Diagnostics.Process.GetProcessesByName("AvroKeyboard"))
        {
            p.CloseMainWindow();
            p.Dispose();
        }
    }

    // ---- report ----------------------------------------------------------------

    void CopyReport_Click(object sender, RoutedEventArgs e)
    {
        var package = new DataPackage();
        package.SetText(DoctorChecks.Report(CurrentRows));
        Clipboard.SetContent(package);
        App.Main?.Toast.ShowOk(Strings.S("doctor_report_copied"));
    }
}

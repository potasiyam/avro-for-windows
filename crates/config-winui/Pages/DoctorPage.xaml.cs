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
    /// vanish when the other rows refresh.
    DoctorRow? _typingRow;

    public DoctorPage()
    {
        InitializeComponent();
        ApplyStrings();
        Strings.LangChanged += () => DispatcherQueue.TryEnqueue(ApplyStrings);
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
                    $"{Strings.S("doctor_typing_na")} ({outcome.Reason})"),
            };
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

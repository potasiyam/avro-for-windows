using AvroKeyboardConfig.Core;
using AvroKeyboardConfig.Services;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Windows.ApplicationModel.DataTransfer;
using Windows.UI;

namespace AvroKeyboardConfig.Pages;

/// Status row view-model for the templated ItemsControl (static-function
/// visibility per the winui-design skill — no IValueConverter). Rows are
/// rebuilt wholesale on every reprobe, so their x:Bind stays OneTime.
public sealed record StatusRow(
    string Key,
    Health.Status State,
    string Title,
    string Detail,
    string? ActionLabel);

public sealed partial class HomePage : Page
{
    /// Session view of the active input. Starts as this thread's composed
    /// per-thread truth (#148) - the scalar mirror only when this thread
    /// never hosted the TIP; an explicit switch here updates it (the
    /// registry values change only when the DLL next publishes).
    bool? _active;

    // The hero exists twice (wide side-by-side / narrow stacked) with paired
    // controls. Every state write goes through these tuples — no per-control
    // N-suffix writes to drift apart.
    (TextBlock Title, TextBlock Sub)[] _inputHero = null!;
    (Border Roundel, FontIcon Glyph, AnimatedIcon Check, TextBlock Title, TextBlock Sub)[] _healthHero = null!;
    Button[] _switchButtons = null!;
    Button[] _rerunButtons = null!;

    public HomePage()
    {
        InitializeComponent();
        _inputHero = new[] { (InputTitle, InputSub), (InputTitleN, InputSubN) };
        _healthHero = new[]
        {
            (HealthRoundel, HealthGlyph, HealthCheck, HealthTitle, HealthSub),
            (HealthRoundelN, HealthGlyphN, HealthCheckN, HealthTitleN, HealthSubN),
        };
        _switchButtons = new[] { SwitchInput, SwitchInputN };
        _rerunButtons = new[] { HeroReRun, HeroReRunN };

        _active = Persist.InputModeNow();
        // ApplyStrings() also refreshes the input hero and reprobes, so the
        // initial render is a single pass.
        ApplyStrings();
        PageScroll.SizeChanged += (_, e) => Ui.PageSizing(PageScroll, PageColumn, e.NewSize, narrow =>
        {
            WideHero.Visibility = narrow ? Visibility.Collapsed : Visibility.Visible;
            NarrowHero.Visibility = narrow ? Visibility.Visible : Visibility.Collapsed;
        });
        // "More below" cue (#110): extent changes on resize, on language flip
        // (re-wrap) and on Reprobe (status rows rebuilt) — cover all three.
        PageScroll.SizeChanged += (_, _) => UpdateScrollAffordance();
        Strings.LangChanged += () => DispatcherQueue.TryEnqueue(ApplyStrings);
        App.Main?.SetFooterState(_active);
    }

    // Static visibility/icon functions for x:Bind (skill: prefer these over
    // converters). Fixed colors — code-side theme-brush lookup would not
    // resolve ThemeDictionaries.
    public static Visibility HasAction(string? label) =>
        string.IsNullOrEmpty(label) ? Visibility.Collapsed : Visibility.Visible;

    public static string GlyphFor(Health.Status s) => s switch
    {
        Health.Status.Ok => "\uE73E",
        Health.Status.Fail => "\uE711",
        _ => "\uE7BA",
    };

    public static Brush BrushFor(Health.Status s) => new SolidColorBrush(s switch
    {
        Health.Status.Ok => Color.FromArgb(0xFF, 0x0F, 0x7B, 0x0F),
        Health.Status.Fail => Color.FromArgb(0xFF, 0xC4, 0x2B, 0x1C),
        _ => Color.FromArgb(0xFF, 0x8A, 0x8A, 0x8A),
    });

    void ApplyStrings()
    {
        PageTitle.Text = Strings.S("nav_home");
        GoToHeader.Text = UiText.Section("quick_title");
        StatusHeader.Text = UiText.Section("section_status");
        DisplayHeader.Text = UiText.Section("section_display");
        DangerHeader.Text = UiText.Section("section_recovery");

        GoToTyping.Header = Strings.S("nav_typing");
        GoToDictionary.Header = Strings.S("nav_dictionary");
        GoToPlayground.Header = Strings.S("nav_playground");
        ThemeCard.Header = Strings.S("theme_title");
        ThemeCard.Description = Strings.S("theme_sub");
        ResetCard.Header = Strings.S("reset_title");
        ResetCard.Description = Strings.S("reset_sub");

        foreach (var b in _rerunButtons) b.Content = Strings.S("rerun_checks");
        foreach (var b in _switchButtons) b.Content = Strings.S("btn_switch");
        ResetBtn.Content = Strings.S("btn_reset");

        foreach (var b in _rerunButtons) AutomationProperties.SetName(b, Strings.S("rerun_checks"));
        foreach (var b in _switchButtons) AutomationProperties.SetName(b, Strings.S("a11y_switch_input"));
        AutomationProperties.SetName(ThemeCombo, Strings.S("theme_title"));
        AutomationProperties.SetName(ResetBtn, Strings.S("reset_title"));

        ThemeSystemItem.Content = Strings.S("theme_system");
        ThemeDarkItem.Content = Strings.S("theme_dark");
        ThemeLightItem.Content = Strings.S("theme_light");

        UpdateInputHero();
        // The page is NavigationCacheMode=Required: after a live language
        // flip the cached health hero and row action labels must re-render
        // too, not only the input card.
        Reprobe();
        UpdateScrollAffordance();
    }

    // ---- scroll affordance ---------------------------------------------------

    void PageScroll_ViewChanged(object sender, ScrollViewerViewChangedEventArgs e)
        => UpdateScrollAffordance();

    /// The fold cue is visible exactly while more content lies below: the
    /// page scrolls AND we are not at its end (>1 px epsilons guard the
    /// borderline no-scroll case).
    void UpdateScrollAffordance()
    {
        var show = PageScroll.ScrollableHeight > 1
            && PageScroll.VerticalOffset < PageScroll.ScrollableHeight - 1;
        MoreBelow.Visibility = show ? Visibility.Visible : Visibility.Collapsed;
    }

    // ---- input hero --------------------------------------------------------

    void UpdateInputHero()
    {
        bool bangla = _active ?? true;
        string title = bangla ? Strings.S("btn_avro") : Strings.S("btn_english");
        string sub = bangla
            ? Strings.S("input_live_avro_sub")
            : Strings.S("input_live_english_sub");
        foreach (var (titleBlock, subBlock) in _inputHero)
        {
            titleBlock.Text = title;
            subBlock.Text = sub;
        }
    }

    void SwitchInput_Click(object sender, RoutedEventArgs e)
    {
        bool toBangla = !(_active ?? true);
        bool ok = toBangla ? SwitchInterop.SwitchToBangla() : SwitchInterop.SwitchToEnglish();
        if (!ok)
        {
            App.Main?.Toast.ShowError(toBangla
                ? Strings.S("msg_bangla_activate_failed")
                : Strings.S("msg_english_layout_missing"));
            return;
        }
        _active = toBangla;
        UpdateInputHero();
        App.Main?.SetFooterState(_active);
        App.Main?.Toast.ShowOk(toBangla
            ? Strings.S("msg_bangla_active")
            : Strings.S("msg_english_active"));
    }

    // ---- health hero + status rows ------------------------------------------

    void RerunChecks_Click(object sender, RoutedEventArgs e)
    {
        Reprobe();
        App.Main?.Toast.ShowOk(Strings.S("checks_rerun"));
    }

    void Reprobe()
    {
        var probes = Health.RunAll(Persist.LoadLocaleTag()).ToList();
        StatusRows.ItemsSource = probes
            .Select(p => new StatusRow(
                p.Kind.ToString(),
                p.Status,
                p.Title,
                p.Detail,
                ActionLabelFor(p)))
            .ToList();
        UpdateHealthHero(probes);
        UpdateScrollAffordance();
    }

    void UpdateHealthHero(List<Health.Probe> probes)
    {
        int fails = probes.Count(p => p.Status == Health.Status.Fail);
        int unknowns = probes.Count(p => p.Status == Health.Status.Unknown);
        var roundel = new SolidColorBrush(fails > 0
            ? Color.FromArgb(0xFF, 0xC4, 0x2B, 0x1C)
            : unknowns > 0
                ? Color.FromArgb(0xFF, 0x8A, 0x8A, 0x8A)
                : Color.FromArgb(0xFF, 0x0F, 0x7B, 0x0F));
        string glyph = fails > 0 ? "\uE711" : unknowns > 0 ? "\uE7BA" : "\uE73E";
        string title = fails > 0
            ? string.Format(
                Strings.S(fails == 1 ? "health_fail_one_fmt" : "health_fail_many_fmt"),
                Strings.Current.Digits(fails.ToString()))
            : Strings.S("health_ok_title");
        string sub = fails > 0
            ? Strings.S("health_fail_sub")
            : unknowns > 0
                ? Strings.S("health_unknown_sub")
                : Strings.S("health_ok_sub");

        foreach (var (card, icon, check, titleBlock, subBlock) in _healthHero)
        {
            card.Background = roundel;
            // All-pass gets the animated accept draw-in; fail/warn keep the
            // static FontIcon glyphs (the accept source has no cross variants).
            bool allPass = fails == 0 && unknowns == 0;
            icon.Visibility = allPass ? Visibility.Collapsed : Visibility.Visible;
            check.Visibility = allPass ? Visibility.Visible : Visibility.Collapsed;
            if (!allPass)
                icon.Glyph = glyph;
            titleBlock.Text = title;
            subBlock.Text = sub;
            if (allPass)
            {
                AnimatedIcon.SetState(check, "Normal");
                DispatcherQueue.TryEnqueue(() => AnimatedIcon.SetState(check, "PointerOver"));
            }
        }
    }

    static string? ActionLabelFor(Health.Probe probe) => probe.Kind switch
    {
        Health.Kind.Registration when probe.Status == Health.Status.Fail => Strings.S("btn_copy_fix"),
        Health.Kind.InputList when probe.Status == Health.Status.Fail => Strings.S("btn_repair"),
        Health.Kind.Dictionary when probe.Status == Health.Status.Ok => Strings.S("btn_open"),
        _ => null,
    };

    void StatusAction_Click(object sender, RoutedEventArgs e)
    {
        if ((sender as Button)?.Tag is not string key) return;
        var probe = Health.RunAll(Persist.LoadLocaleTag()).First(p => p.Kind.ToString() == key);
        switch (probe.Kind)
        {
            case Health.Kind.Registration when probe.Status == Health.Status.Fail:
                // The repair target is the DLL beside this app, not the
                // (possibly missing) registered path — and a valid HKCU
                // registration reads Ok, so no repair is offered for it.
                var package = new DataPackage();
                package.SetText(Health.RepairCommand());
                Clipboard.SetContent(package);
                App.Main?.Toast.ShowOk(Strings.S("msg_repair_copied"));
                break;
            case Health.Kind.InputList when probe.Status == Health.Status.Fail:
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
            case Health.Kind.Dictionary when probe.Status == Health.Status.Ok:
                if (File.Exists(probe.Detail))
                    System.Diagnostics.Process.Start("explorer.exe", $"/select,\"{probe.Detail}\"");
                break;
        }
    }

    // ---- theme picker -------------------------------------------------------

    void ThemeCombo_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (App.Main is null) return;
        var mode = ThemeCombo.SelectedIndex switch
        {
            1 => ThemeMode.Dark,
            2 => ThemeMode.Light,
            _ => ThemeMode.System,
        };
        App.Main.ApplyTheme(mode);
    }

    // ---- go-to rows --------------------------------------------------------

    void GoToTyping_Click(object sender, RoutedEventArgs e) => App.Main?.Navigate("typing");
    void GoToPlayground_Click(object sender, RoutedEventArgs e) => App.Main?.Navigate("playground");
    void GoToDictionary_Click(object sender, RoutedEventArgs e) => App.Main?.Navigate("dictionary");

    // ---- danger zone -------------------------------------------------------

    // Destructive confirmation per the winui-design skill: ContentDialog with
    // a verb-labelled primary, Cancel as the default, and the consequence
    // (plus what is kept) stated in the body.
    async void Reset_Click(object sender, RoutedEventArgs e)
    {
        try
        {
            var dialog = new ContentDialog
            {
                Title = Strings.S("reset_title"),
                Content = Strings.S("reset_armed_note"),
                PrimaryButtonText = Strings.S("btn_confirm_reset"),
                CloseButtonText = Strings.S("btn_cancel"),
                DefaultButton = ContentDialogButton.Close,
                XamlRoot = Content.XamlRoot,
            };
            if (await dialog.ShowAsync() != ContentDialogResult.Primary)
                return;

            if (Persist.ResetAll())
            {
                Reload.BumpSettingsVersion();
                AppState.ReloadFromRegistry();
                Reprobe();
                App.Main?.Toast.ShowSuccess(Strings.S("reset_done"));
            }
            else
            {
                App.Main?.Toast.ShowError(Strings.S("reset_failed"));
            }
        }
        catch (Exception ex)
        {
            // An exception escaping this async void would be rethrown on the
            // dispatcher with the dialog still open - report and stay alive.
            DebugLog.Append($"HomePage.Reset: {ex}");
            App.Main?.Toast.ShowError(Strings.S("reset_failed"));
        }
    }
}

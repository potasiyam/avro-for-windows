using AvroKeyboardConfig.Core;
using AvroKeyboardConfig.Services;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Windows.ApplicationModel.DataTransfer;
using Windows.UI;

namespace AvroKeyboardConfig.Pages;

public sealed partial class HomePage : Page
{
    /// Session view of the active input. Starts as the DLL's ModeOpen mirror;
    /// an explicit switch here updates it (ModeOpen itself only changes when
    /// the DLL next toggles).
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

        _active = Persist.ModeOpen();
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

    // Static visibility helper for x:Bind (skill: prefer these over
    // converters).
    public static Visibility HasAction(string? label) =>
        string.IsNullOrEmpty(label) ? Visibility.Collapsed : Visibility.Visible;

    void ApplyStrings()
    {
        PageTitle.Text = Strings.S("nav_home");
        GoToHeader.Text = UiText.Section("quick_title");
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
        HeroDoctor.Content = Strings.S("nav_doctor");
        HeroDoctorN.Content = Strings.S("nav_doctor");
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
        UpdateHealthHero(DoctorChecks.RunAll(Persist.LoadLocaleTag()));
        UpdateScrollAffordance();
    }

    void UpdateHealthHero(List<DoctorRow> rows)
    {
        int fails = rows.Count(r => r.Status == Health.Status.Fail);
        int soft = rows.Count(r => r.Status is Health.Status.Warn or Health.Status.Unknown);
        var roundel = new SolidColorBrush(fails > 0
            ? Color.FromArgb(0xFF, 0xC4, 0x2B, 0x1C)
            : soft > 0
                ? Color.FromArgb(0xFF, 0x8A, 0x8A, 0x8A)
                : Color.FromArgb(0xFF, 0x0F, 0x7B, 0x0F));
        string glyph = fails > 0 ? "\uE711" : soft > 0 ? "\uE7BA" : "\uE73E";
        // One template for the whole summary; the count substituted into it
        // is the same count the template is chosen by.
        int attention = fails + soft;
        string title = attention > 0
            ? string.Format(
                Strings.S(attention == 1 ? "health_fail_one_fmt" : "health_fail_many_fmt"),
                Strings.Current.Digits(attention.ToString()))
            : Strings.S("health_ok_title");
        string sub = fails > 0
            ? Strings.S("health_fail_sub")
            : soft > 0
                ? Strings.S("health_unknown_sub")
                : Strings.S("health_ok_sub");

        foreach (var (card, icon, check, titleBlock, subBlock) in _healthHero)
        {
            card.Background = roundel;
            // All-pass gets the animated accept draw-in; fail/warn keep the
            // static FontIcon glyphs (the accept source has no cross variants).
            bool allPass = fails == 0 && soft == 0;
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

    void Doctor_Click(object sender, RoutedEventArgs e) => App.Main?.Navigate("doctor");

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

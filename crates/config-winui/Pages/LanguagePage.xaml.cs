using AvroKeyboardConfig.Controls;
using AvroKeyboardConfig.Core;
using AvroKeyboardConfig.Services;
using DispatcherQueueTimer = Microsoft.UI.Dispatching.DispatcherQueueTimer;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Windows.System;

namespace AvroKeyboardConfig.Pages;

public sealed partial class LanguagePage : SettingsPage
{
    bool _capturing;

    public LanguagePage()
    {
        InitializeComponent();
        LoadState();
        ApplyStrings();
        WireShell(PageScroll, PageColumn);
        // Fold cue (#111): the scroll extent changes on resize, on language
        // flip (re-wrap) and on the hidden-apps list rebuild.
        PageScroll.SizeChanged += (_, _) => UpdateFoldCue();
        UpdateFoldCue();
        IsLoading = false;
    }

    void PageScroll_ViewChanged(object sender, ScrollViewerViewChangedEventArgs e) => UpdateFoldCue();

    void UpdateFoldCue() => FoldCue.Update(PageScroll, MoreBelow);

    // At the string-swap / list-rebuild sites the layout pass has not produced
    // the new extent yet, so a synchronous measure reads the pre-change height.
    // Re-run on the queue so the cue reflects the re-wrapped page.
    void QueueFoldCueUpdate() => PageScroll.DispatcherQueue.TryEnqueue(UpdateFoldCue);

    protected override void ApplyStrings()
    {
        PageTitle.Text = Strings.S("nav_language");
        AppLangHeader.Text = UiText.Section("section_app_lang");
        LocaleHeader.Text = UiText.Section("section_locale");
        WindowsHeader.Text = UiText.Section("section_windows");
        HotkeyHeader.Text = UiText.Section("section_hotkey");
        StartupHeader.Text = UiText.Section("section_startup");

        // Row titles without catalog keys keep their EN literals (the bn
        // catalog covers the section headers and control labels above).
        LangCard.Header = Strings.S("lang_card_header");
        LangEn.Content = Strings.S("applang_en_title");
        LangBn.Content = Strings.S("applang_bn_title");
        LocaleCard.Header = Strings.S("locale_card_header");
        LocaleBd.Content = "bn-BD (বাংলা, বাংলাদেশ)";
        LocaleIn.Content = "bn-IN (বাংলা, ভারত)";
        PerAppCard.Header = Strings.S("perapp_title");
        PerAppCard.Description = Strings.S("perapp_sub");
        // A11y names match the visible card headers (issue #103): the
        // toggles carry no Header of their own, so bind the same strings.
        AutomationProperties.SetName(PerAppToggle, Strings.S("perapp_title"));
        HotkeyCard.Header = Strings.S("hotkey_title");
        HotkeyCard.Description = Strings.S("hotkey_sub");
        ChangeHotkey.Content = Strings.S("btn_change");
        CaptureBox.PlaceholderText = Strings.S("capture_prompt");
        HotkeyTip.Title = Strings.S("hotkey_title");
        HotkeyTip.Subtitle = Strings.S("capture_prompt");
        PillCard.Header = Strings.S("pill_title");
        PillCard.Description = Strings.S("pill_sub");
        AutomationProperties.SetName(PillToggle, Strings.S("pill_title"));
        PillAppsCard.Header = Strings.S("pill_apps_title");
        PillAppsCard.Description = Strings.S("pill_apps_sub");
        PillAppsEmpty.Text = Strings.S("pill_apps_empty");
        RefreshPillApps();
        QueueFoldCueUpdate();
        TkbCard.Header = Strings.S("tkb_title");
        TkbCard.Description = Strings.S("tkb_sub");
        AutomationProperties.SetName(TkbAwareToggle, Strings.S("tkb_title"));
        StartupCard.Header = Strings.S("startup_title");
        StartupCard.Description = Strings.S("startup_sub");
        AutomationProperties.SetName(StartupToggle, Strings.S("startup_title"));
        QueueFoldCueUpdate();
    }

    void LoadState()
    {
        LangGroup.SelectedIndex = Persist.LoadUiLang() == Lang.Bn ? 1 : 0;
        LocaleGroup.SelectedIndex = Persist.LoadLocaleTag() == "bn-IN" ? 1 : 0;
        PerAppToggle.IsOn = Persist.PerAppInput() ?? false;
        PillToggle.IsOn = Persist.LoadTouchModePill();
        TkbAwareToggle.IsOn = Persist.LoadTouchKeyboardAware();
        StartupToggle.IsOn = Persist.StartsWithWindows();
        RefreshHotkeyChips();
    }

    /// Physical modifier state for the hotkey capture. Lives in the page (it
    /// needs the WinUI input source, so it is UI-layer, not Core). Win is
    /// deliberately not offered: registry-only territory in the Rust app too.
    static uint CurrentMods()
    {
        var state = Microsoft.UI.Input.InputKeyboardSource.GetKeyStateForCurrentThread;
        uint mods = 0;
        if (state(VirtualKey.Control).HasFlag(Windows.UI.Core.CoreVirtualKeyStates.Down)) mods |= HotkeyFormat.ModCtrl;
        if (state(VirtualKey.Menu).HasFlag(Windows.UI.Core.CoreVirtualKeyStates.Down)) mods |= HotkeyFormat.ModAlt;
        if (state(VirtualKey.Shift).HasFlag(Windows.UI.Core.CoreVirtualKeyStates.Down)) mods |= HotkeyFormat.ModShift;
        return mods;
    }

    // ---- app language ----------------------------------------------------------

    void LangGroup_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (IsLoading) return;
        var lang = LangGroup.SelectedIndex == 1 ? Lang.Bn : Lang.En;
        if (lang == Strings.Current) return;
        // SetLang persists UiLang and raises LangChanged — the shell swaps live.
        Strings.SetLang(lang);
    }

    // ---- locale entry -------------------------------------------------------------

    void LocaleGroup_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (IsLoading) return;
        var tag = LocaleGroup.SelectedIndex == 1 ? "bn-IN" : "bn-BD";
        if (tag == Persist.LoadLocaleTag()) return;
        if (Persist.SaveLocaleTag(tag))
            App.Main?.Toast.ShowOk(string.Format(Strings.S("msg_locale_entry_fmt"), tag));
    }

    // ---- per-app input ----------------------------------------------------------------

    async void PerAppToggle_Toggled(object sender, RoutedEventArgs e)
    {
        if (IsLoading) return;
        // The cmdlet wait is up to 15 s - await it off the UI thread and keep
        // the toggle from stacking a second request while it runs.
        PerAppToggle.IsEnabled = false;
        try
        {
            if (await Persist.SetPerAppInputAsync(PerAppToggle.IsOn))
                App.Main?.Toast.ShowOk(Strings.S("msg_saved"));
            else
                App.Main?.Toast.ShowError(Strings.S("msg_perapp_failed"));
        }
        catch (Exception ex)
        {
            DebugLog.Append($"LanguagePage.PerAppToggle: {ex}");
            App.Main?.Toast.ShowError(Strings.S("msg_perapp_failed"));
        }
        finally
        {
            PerAppToggle.IsEnabled = true;
        }
    }

    // ---- hotkey ---------------------------------------------------------------------

    void RefreshHotkeyChips()
    {
        var (vkHex, modsDec) = Persist.LoadModeSwitchKey();
        var (vk, mods) = HotkeyFormat.Parse(vkHex, modsDec);
        HotkeyChips.ItemsSource = HotkeyFormat.ComboParts(vk, mods);
    }

    void ChangeHotkey_Click(object sender, RoutedEventArgs e)
    {
        _capturing = !_capturing;
        CaptureBox.Visibility = _capturing ? Visibility.Visible : Visibility.Collapsed;
        if (_capturing)
        {
            // First-time hint per the skill's feedback map (TeachingTip).
            if (!_tipShown)
            {
                _tipShown = true;
                HotkeyTip.IsOpen = true;
            }
            CaptureBox.Focus(FocusState.Programmatic);
        }
    }

    bool _tipShown;

    async void CaptureBox_KeyDown(object sender, Microsoft.UI.Xaml.Input.KeyRoutedEventArgs e)
    {
        if (!_capturing) return;
        e.Handled = true;
        if (e.Key == VirtualKey.Escape)
        {
            EndCapture();
            return;
        }
        uint? vk = HotkeyFormat.AcceptedVk((uint)e.Key);
        if (vk is null)
        {
            App.Main?.Toast.ShowError(Strings.S("msg_hotkey_key_invalid"));
            return;
        }
        uint mods = CurrentMods();
        // A modifier is required for letters and digits (a bare letter would
        // be untypeable everywhere); bare F-keys are classic-Avro compatible
        // but warned about below. Win is not offered, so a held Win must not
        // slip through the bare path and be silently dropped.
        if (mods == 0 && (!HotkeyFormat.BareAllowed(vk.Value) || WinDown()))
        {
            App.Main?.Toast.ShowError(Strings.S("msg_hotkey_needs_modifier"));
            return;
        }
        // One capture at a time: the dialog (if any) owns input from here, so
        // the box is retired before the await and no stray key event can
        // double-fire.
        EndCapture();
        try
        {
            if (mods == 0)
            {
                var dialog = new ContentDialog
                {
                    Title = string.Format(Strings.S("hotkey_bare_title"), HotkeyFormat.VkLabel(vk.Value)),
                    Content = string.Format(Strings.S("hotkey_bare_body"), HotkeyFormat.VkLabel(vk.Value)),
                    PrimaryButtonText = Strings.S("hotkey_bare_use"),
                    CloseButtonText = Strings.S("btn_cancel"),
                    DefaultButton = ContentDialogButton.Close,
                    XamlRoot = Content.XamlRoot,
                };
                if (await dialog.ShowAsync() != ContentDialogResult.Primary)
                {
                    // Cancel keeps the capture armed so another combo can be
                    // tried, matching the toast rejections above.
                    _capturing = true;
                    CaptureBox.Visibility = Visibility.Visible;
                    CaptureBox.Focus(FocusState.Programmatic);
                    return;
                }
            }
            // The saver bumps SettingsVersion itself: the host re-registers
            // the global hotkey on that signal (issue #96).
            if (Persist.SaveModeSwitchKey($"0x{vk.Value:X}", mods.ToString()))
            {
                RefreshHotkeyChips();
                // #121 moved the footer text into FooterHint.For: refresh
                // recomputes it from the saved combo and the active language.
                App.Main?.RefreshFooterHint();
                App.Main?.Toast.ShowOk(Strings.S("msg_hotkey_saved"));
                WatchHotkeyRegistration(vk.Value, mods);
            }
            else
            {
                App.Main?.Toast.ShowError(Strings.S("msg_setting_save_failed"));
            }
        }
        catch (Exception ex)
        {
            // An exception escaping this async void would be rethrown on the
            // dispatcher (App turns it into a fatal box) - report and stay alive.
            DebugLog.Append($"LanguagePage.CaptureBox: {ex}");
            App.Main?.Toast.ShowError(Strings.S("msg_setting_save_failed"));
        }
    }

    /// Win is deliberately not offered as a hotkey modifier, so a held Win
    /// must never be read as "no modifier" (that would save the key alone).
    static bool WinDown()
    {
        var state = Microsoft.UI.Input.InputKeyboardSource.GetKeyStateForCurrentThread;
        return state(VirtualKey.LeftWindows).HasFlag(Windows.UI.Core.CoreVirtualKeyStates.Down)
            || state(VirtualKey.RightWindows).HasFlag(Windows.UI.Core.CoreVirtualKeyStates.Down);
    }

    void EndCapture()
    {
        _capturing = false;
        CaptureBox.Visibility = Visibility.Collapsed;
    }

    // ---- registration watch (#115) -------------------------------------------
    //
    // The save toast above is instant; the host re-registers asynchronously
    // and may fail (combo owned elsewhere). Watch the host-published status
    // for this save's version: a confirmed failure supersedes the OK toast
    // with an error; success/timeout/host-down stay silent (the combo IS
    // saved to the registry either way and registers on the next host start).
    DispatcherQueueTimer? _hotkeyWatchTimer;
    int _hotkeyWatchTicks;

    void WatchHotkeyRegistration(uint vk, uint mods)
    {
        uint version = Reload.SettingsVersion();
        _hotkeyWatchTimer?.Stop();
        _hotkeyWatchTimer = DispatcherQueue.CreateTimer();
        _hotkeyWatchTicks = 0;
        _hotkeyWatchTimer.Interval = TimeSpan.FromMilliseconds(100);
        _hotkeyWatchTimer.Tick += (_, _) =>
        {
            try
            {
                _hotkeyWatchTicks++;
                if (Reload.SettingsVersion() != version)
                {
                    _hotkeyWatchTimer.Stop(); // a newer save owns the toast now
                    return;
                }
                var verdict = HostStatus.HotkeyRegistrationVerdict(
                    HostStatus.PublishedHotkeyStatus(), vk, mods, version, HostStatus.HostRunning());
                if (verdict == HostStatus.HotkeyRegVerdict.Failed)
                {
                    App.Main?.Toast.ShowError(Strings.S("msg_hotkey_register_failed"));
                    _hotkeyWatchTimer.Stop();
                }
                else if (verdict == HostStatus.HotkeyRegVerdict.Confirmed || _hotkeyWatchTicks >= 20)
                {
                    _hotkeyWatchTimer.Stop();
                }
            }
            catch
            {
                // Registry unreachable mid-watch: stop rather than tick forever.
                _hotkeyWatchTimer?.Stop();
            }
        };
        _hotkeyWatchTimer.Start();
    }

    // ---- touch mode pill (#133 Ruling C) ------------------------------------------

    void PillToggle_Toggled(object sender, RoutedEventArgs e)
    {
        if (IsLoading) return;
        // The DLL polls SettingsVersion per keystroke — a bump recreates or
        // removes the pill in every already-open app without a restart.
        if (Persist.SaveTouchModePill(PillToggle.IsOn))
        {
            Reload.BumpSettingsVersion();
            App.Main?.Toast.ShowOk(Strings.S("msg_saved"));
        }
        else
            App.Main?.Toast.ShowError(Strings.S("msg_setting_save_failed"));
    }

    /// The per-app opt-out list, rebuilt from the hive: one row per app with
    /// a remove button. Apps are added from the pill's right-click menu in
    /// the app itself. The list is rebuilt on load/refresh only; a menu-side
    /// change while this page is open would need a SettingsVersion hook.
    void RefreshPillApps()
    {
        var apps = Persist.LoadTouchModePillHiddenApps()
            .Distinct(StringComparer.OrdinalIgnoreCase)
            .ToList();
        PillAppsPanel.Children.Clear();
        foreach (var app in apps)
        {
            var row = new Grid { ColumnSpacing = 8 };
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            var name = new TextBlock { Text = app, VerticalAlignment = VerticalAlignment.Center };
            var remove = new Button { Content = "\u2715", Tag = app };
            Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(remove, Strings.S("pill_apps_remove"));
            remove.Click += RemovePillApp_Click;
            Grid.SetColumn(remove, 1);
            row.Children.Add(name);
            row.Children.Add(remove);
            PillAppsPanel.Children.Add(row);
        }
        PillAppsEmpty.Visibility = apps.Count == 0 ? Visibility.Visible : Visibility.Collapsed;
    }

    void RemovePillApp_Click(object sender, RoutedEventArgs e)
    {
        if (IsLoading) return;
        if (sender is not Button { Tag: string app }) return;
        if (!Persist.RemoveTouchModePillHiddenApp(app))
        {
            App.Main?.Toast.ShowError(Strings.S("msg_setting_save_failed"));
            return;
        }
        RefreshPillApps();
        QueueFoldCueUpdate();
        Reload.BumpSettingsVersion();
        App.Main?.Toast.ShowOk(Strings.S("msg_saved"));
    }

    // ---- touch-keyboard state (#188) ----------------------------------------------

    void TkbAwareToggle_Toggled(object sender, RoutedEventArgs e)
    {
        if (IsLoading) return;
        // The host re-reads the value every time the tray menu opens, so no
        // SettingsVersion bump is needed here.
        if (Persist.SaveTouchKeyboardAware(TkbAwareToggle.IsOn))
            App.Main?.Toast.ShowOk(Strings.S("saved_generic"));
        else
            App.Main?.Toast.ShowError(Strings.S("msg_setting_save_failed"));
    }

    // ---- startup ---------------------------------------------------------------------

    void StartupToggle_Toggled(object sender, RoutedEventArgs e)
    {
        if (IsLoading) return;
        if (Persist.SetStartsWithWindows(StartupToggle.IsOn))
            App.Main?.Toast.ShowOk(Strings.S("msg_saved"));
        else
            App.Main?.Toast.ShowError(Strings.S("msg_startup_failed"));
    }
}

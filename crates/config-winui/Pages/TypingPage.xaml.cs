using AvroKeyboardConfig.Core;
using AvroKeyboardConfig.Services;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Navigation;

namespace AvroKeyboardConfig.Pages;

public sealed partial class TypingPage : SettingsPage
{
    /// The page is NavigationCacheMode=Required: after the first visit the
    /// same instance re-enters the tree, and that re-entry skips the
    /// first-load measure (issue #166).
    bool _shownOnce;

    public TypingPage()
    {
        InitializeComponent();
        LoadFromState();
        ApplyStrings();
        WireShell(PageScroll, PageColumn);
        PresetSelector.Loaded += (_, _) => BringSelectedPresetIntoView();
        AppState.OptionsChanged += HandleOptionsChanged;
    }

    protected override void OnNavigatedTo(NavigationEventArgs e)
    {
        base.OnNavigatedTo(e);
        bool reentry = PageReturnLayout.NeedsRecovery(_shownOnce);
        _shownOnce = true;
        // Defer past the navigation handling: the recovery must run after the
        // re-entered tree has a dispatcher turn, not inside the navigate call.
        if (reentry)
            DispatcherQueue.TryEnqueue(DispatcherQueuePriority.Low, RecoverExpanderLayout);
    }

    /// Issue #166: returning to this cached page re-enters the tree without
    /// the first-load measure, so the SettingsExpanders can keep their
    /// pre-unload layout (content measured at 0, next section arranged on
    /// top of it). Force a measure of the page, then re-run the expand
    /// storyboard of every section the user left expanded by collapsing and
    /// re-expanding it - the Expander only refreshes TemplateSettings.
    /// ContentHeight on its content's SizeChanged, which an already-active
    /// ExpandDown state never raises. Collapsed sections stay collapsed.
    /// The ItemsHeader workaround above is what makes the re-measure see a
    /// real content height; do not move the cards back to Items.
    void RecoverExpanderLayout()
    {
        // The enqueue can outlive the page: a fast navigate-away must not
        // touch a tree that already left the visual tree. When the callback
        // ran before Loaded the recovery is not dropped - it retries once on
        // the next Loaded, so #166 cannot persist silently.
        if (!IsLoaded)
        {
            Loaded -= RetryRecoveryOnLoaded;
            Loaded += RetryRecoveryOnLoaded;
            return;
        }

        // The collapse -> UpdateLayout -> expand passes clamp the offset
        // against the shrunken extent and never restore it, so keep the
        // user's position and put it back once the layout has settled.
        double offset = PageScroll.VerticalOffset;

        PageColumn.InvalidateMeasure();
        PageScroll.UpdateLayout();

        foreach (var expander in new[] { PhoneticExpander, SuggestionsExpander, ExperimentalExpander, CompatExpander })
        {
            foreach (var expanded in PageReturnLayout.ExpandedStateSequence(expander.IsExpanded))
            {
                expander.IsExpanded = expanded;
                // Settle each state before the next write: the expand pass
                // must measure the cards while they are already visible.
                PageScroll.UpdateLayout();
            }
        }

        PageScroll.ChangeView(null, offset, null, disableAnimation: true);
    }

    void RetryRecoveryOnLoaded(object sender, RoutedEventArgs e)
    {
        Loaded -= RetryRecoveryOnLoaded;
        RecoverExpanderLayout();
    }

    protected override void ApplyStrings()
    {
        PageTitle.Text = Strings.S("nav_typing");
        CustomChipText.Text = Strings.S("chip_custom");

        PhoneticExpander.Header = UiText.Section("section_phonetic");
        AutoCard.Header = Strings.S("auto_title");
        AutoCard.Description = Strings.S("auto_sub");
        JoNuktaCard.Header = Strings.S("jonukta_title");
        JoNuktaCard.Description = Strings.S("jonukta_sub");
        PipeCard.Header = Strings.S("pipe_title");
        PipeCard.Description = Strings.S("pipe_sub");

        SuggestionsExpander.Header = UiText.Section("section_suggestions");
        ModeCard.Header = Strings.S("mode_title");
        ModeCard.Description = Strings.S("mode_sub");
        ModeDictItem.Content = Strings.S("mode_dict");
        ModeCharItem.Content = Strings.S("mode_char");
        ModeOnlyItem.Content = Strings.S("mode_only");
        PreviewCard.Header = Strings.S("preview_title");
        PreviewCard.Description = Strings.S("preview_sub");
        TabCard.Header = Strings.S("tab_title");
        TabCard.Description = Strings.S("tab_sub");
        FollowCard.Header = Strings.S("caret_title");
        FollowCard.Description = Strings.S("caret_sub");

        ExperimentalExpander.Header = UiText.Section("section_experimental");
        SmartRankCard.Header = Strings.S("smart_title");
        SmartRankCard.Description = Strings.S("smart_sub");
        PredictCard.Header = Strings.S("predict_title");
        PredictCard.Description = Strings.S("predict_sub");
        CompletionCard.Header = Strings.S("complete_title");
        CompletionCard.Description = Strings.S("complete_sub");

        CompatExpander.Header = UiText.Section("section_compat");
        LatinCard.Header = Strings.S("latin_title");
        LatinCard.Description = Strings.S("latin_sub");
    }

    void HandleOptionsChanged()
    {
        if (!IsLoading)
            DispatcherQueue.TryEnqueue(LoadFromState);
    }

    /// Another surface (preset pill, Home reset) changed the shared state —
    /// re-read every control without firing the instant-apply handlers.
    void LoadFromState()
    {
        IsLoading = true;
        var o = AppState.Options;
        AutocorrectToggle.IsOn = o.Autocorrect;
        JoNuktaToggle.IsOn = o.EnableJoNukta;
        PipeToDotToggle.IsOn = o.PipeToDot;
        ModeCombo.SelectedIndex = o.PhoneticMode switch
        {
            PhoneticMode.Dict => 0,
            PhoneticMode.Char => 1,
            _ => 2,
        };
        PreviewToggle.IsOn = o.ShowPrevWindow;
        TabToggle.IsOn = o.TabBrowsing;
        FollowToggle.IsOn = o.FollowCaret;
        SmartRankToggle.IsOn = o.SmartRank;
        PredictToggle.IsOn = o.Predict;
        CompletionToggle.IsOn = o.WordCompletion;
        LatinToggle.IsOn = Persist.LoadLatinPreedit();
        RefreshPills();
        UpdateGating();
        IsLoading = false;
    }

    // ---- presets -------------------------------------------------------------

    void PresetSelector_SelectionChanged(SelectorBar sender, SelectorBarSelectionChangedEventArgs args)
    {
        if (IsLoading) return;
        var selected = sender.Items.FirstOrDefault(i => i.IsSelected);
        if (selected is null) return;
        var preset = Enum.Parse<Preset>((string)selected.Tag!);
        AppState.Apply(o => Presets.Apply(o, preset), Presets.Describe(preset));
        // Presets may flip the preview window (Typewriter) — refresh gating,
        // then scroll the freshly selected pill into view.
        DispatcherQueue.TryEnqueue(() =>
        {
            LoadFromState();
            BringSelectedPresetIntoView();
        });
    }

    void RefreshPills()
    {
        var detected = Presets.Detect(AppState.Options);
        CustomChip.Visibility = detected is null ? Visibility.Visible : Visibility.Collapsed;
        foreach (var (item, preset) in new[]
        {
            (PresetClassic, Preset.Classic),
            (PresetDictFirst, Preset.DictFirst),
            (PresetTypewriter, Preset.Typewriter),
        })
            item.IsSelected = detected == preset;
    }

    /// The SelectorBar shrinks and scrolls at the 420 px minimum window width,
    /// so a programmatically selected preset can end up clipped off-screen.
    /// Bring it back into view; defensive no-op when the internal scroller is
    /// not available (template not applied yet, or changed upstream).
    /// Called from Loaded and after a preset change only — not on every
    /// OptionsChanged, or toggling any option would scroll the page back up.
    void BringSelectedPresetIntoView()
    {
        var selected = PresetSelector.Items.FirstOrDefault(i => i.IsSelected);
        if (selected is null) return;
        // SelectorBar's template hosts an ItemsView, whose template is a
        // ScrollView (which owns the ScrollPresenter) — there is no
        // ScrollViewer in that tree, so guard on the ScrollView.
        if (FindDescendant<ScrollView>(PresetSelector) is null) return;
        selected.StartBringIntoView();
    }

    static T? FindDescendant<T>(DependencyObject root) where T : DependencyObject
    {
        int count = VisualTreeHelper.GetChildrenCount(root);
        for (int i = 0; i < count; i++)
        {
            var child = VisualTreeHelper.GetChild(root, i);
            if (child is T match) return match;
            if (FindDescendant<T>(child) is T nested) return nested;
        }
        return null;
    }

    /// Preview off ⇒ suggestion-dependent options dim to 45% and disable
    /// (mirror of the GPUI gating; Typewriter does this via the preset). The
    /// preview toggle card itself stays enabled — it is the way back.
    void UpdateGating()
    {
        bool on = AppState.Options.ShowPrevWindow;
        foreach (var card in new[] { ModeCard, TabCard, FollowCard, SmartRankCard, PredictCard, CompletionCard })
            Ui.Gate(card, on);
    }

    // ---- instant-apply handlers ----------------------------------------------

    void Apply(Action<EngineOptions> mutate) => AppState.Apply(mutate);

    public void AutocorrectToggle_Toggled(object sender, RoutedEventArgs e)
    { if (!IsLoading) Apply(o => o.Autocorrect = AutocorrectToggle.IsOn); }

    public void JoNuktaToggle_Toggled(object sender, RoutedEventArgs e)
    { if (!IsLoading) Apply(o => o.EnableJoNukta = JoNuktaToggle.IsOn); }

    public void PipeToDotToggle_Toggled(object sender, RoutedEventArgs e)
    { if (!IsLoading) Apply(o => o.PipeToDot = PipeToDotToggle.IsOn); }

    public void ModeCombo_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (IsLoading || ModeCombo.SelectedItem is not ComboBoxItem item) return;
        var mode = (string)item.Tag switch
        {
            "Dict" => PhoneticMode.Dict,
            "Char" => PhoneticMode.Char,
            _ => PhoneticMode.OnlyChar,
        };
        Apply(o => o.PhoneticMode = mode);
        RefreshPills();
    }

    public void PreviewToggle_Toggled(object sender, RoutedEventArgs e)
    {
        if (!IsLoading)
        {
            Apply(o => o.ShowPrevWindow = PreviewToggle.IsOn);
            UpdateGating();
        }
    }

    public void TabToggle_Toggled(object sender, RoutedEventArgs e)
    { if (!IsLoading) Apply(o => o.TabBrowsing = TabToggle.IsOn); }

    public void FollowToggle_Toggled(object sender, RoutedEventArgs e)
    { if (!IsLoading) Apply(o => o.FollowCaret = FollowToggle.IsOn); }

    public void SmartRankToggle_Toggled(object sender, RoutedEventArgs e)
    { if (!IsLoading) Apply(o => o.SmartRank = SmartRankToggle.IsOn); }

    public void PredictToggle_Toggled(object sender, RoutedEventArgs e)
    { if (!IsLoading) Apply(o => o.Predict = PredictToggle.IsOn); }

    public void CompletionToggle_Toggled(object sender, RoutedEventArgs e)
    { if (!IsLoading) Apply(o => o.WordCompletion = CompletionToggle.IsOn); }

    public void LatinToggle_Toggled(object sender, RoutedEventArgs e)
    {
        if (IsLoading) return;
        // LatinPreedit is saved through its own key (persist.rs twin).
        if (Persist.SaveLatinPreedit(LatinToggle.IsOn))
        {
            Reload.BumpSettingsVersion();
            App.Main?.Toast.ShowOk(Strings.S("msg_saved"));
        }
    }
}

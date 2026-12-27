using AvroKeyboardConfig.Core;
using AvroKeyboardConfig.Services;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Windows.ApplicationModel.DataTransfer;
using Windows.Storage.Pickers;

namespace AvroKeyboardConfig.Pages;

public sealed record DictRow(string Key, string Value);

public sealed partial class DictionaryPage : SettingsPage
{
    /// Cross-page access for Playground's "Teach this word" (cached page).
    public static DictionaryPage? Instance { get; private set; }

    UserDict _dict = new();
    bool _dirty;
    int _dirtyEdits;
    bool? _lastFilterShown;
    List<DictRow> _rows = new();

    public DictionaryPage()
    {
        InitializeComponent();
        Instance = this;
        ReloadDict();
        LearnToggle.IsOn = AppState.Options.SaveCandidate;
        ApplyStrings();
        WireShell(PageScroll, PageColumn);
        RowsList.Loaded += (_, _) =>
        {
            // Hand the rail control over the repeater's scroll position (the
            // WASDK ScrollView ↔ AnnotatedScrollBar IScrollController pair).
            RowsScroll.ScrollPresenter.VerticalScrollController = RowsRail.ScrollController;
            RebuildRailLabels();
        };
        AppState.OptionsChanged += () => DispatcherQueue.TryEnqueue(() =>
        {
            if (!IsLoading) SyncGating();
        });
        IsLoading = false;
    }

    protected override void ApplyStrings()
    {
        PageTitle.Text = Strings.S("nav_dictionary");
        ImportBtn.Content = Strings.S("btn_import");
        ExportBtn.Content = Strings.S("btn_export");
        AddBtn.Content = Strings.S("btn_add");
        DiscardBtn.Content = Strings.S("btn_discard");
        SaveBtn.Content = Strings.S("btn_save");
        EntriesHeader.Text = UiText.Section("section_entries");
        AddCard.Header = Strings.S("btn_add");
        AddCard.Description = $"{Strings.S("ph_key")} → {Strings.S("ph_value")}";
        LearnCard.Header = Strings.S("remember_title");
        LearnCard.Description = Strings.S("remember_sub");
        // A11y name must match the visible card header (issue #103) — the
        // toggle itself carries no Header, so bind the same string.
        AutomationProperties.SetName(LearnToggle, Strings.S("remember_title"));
        FilterBox.PlaceholderText = Strings.S("ph_filter");
        ColKey.Text = Strings.S("ph_key");
        ColValue.Text = Strings.S("ph_value");
        EmptyTitle.Text = Strings.S("empty_dict");
        EmptySub.Text = Strings.S("empty_hint");
        Refresh();
    }

    void SyncGating()
    {
        bool on = AppState.Options.ShowPrevWindow;
        LearnCard.IsEnabled = on;
        LearnCard.Opacity = on ? 1.0 : 0.45;
        LearnToggle.IsOn = AppState.Options.SaveCandidate;
    }

    // ---- staging --------------------------------------------------------------

    void ReloadDict()
    {
        _dict = UserDict.Load();
        _dirty = false;
        _dirtyEdits = 0;
        Refresh();
    }

    void Stage()
    {
        _dirty = true;
        _dirtyEdits++;
        Refresh();
    }

    void Refresh()
    {
        // InfoBar gates its rendering on IsOpen (default false) — Visibility
        // alone leaves the bar invisible and absent from the automation tree,
        // so the staged Save/Discard actions were unreachable (found by the
        // 2026-11-30 clean-machine click-through: the bar never appeared in
        // the managed and the NativeAOT build alike). Visibility stays the
        // layout gate: a closed InfoBar keeps its margin.
        DirtyBar.IsOpen = _dirty;
        DirtyBar.Visibility = _dirty ? Visibility.Visible : Visibility.Collapsed;
        DirtyBar.Title = string.Format(
            Strings.S(_dirtyEdits == 1 ? "dirty_one_fmt" : "dirty_many_fmt"),
            Strings.Current.Digits(_dirtyEdits.ToString()));
        DirtyBar.Message = Strings.S("dirty_staged");
        CountText.Text = string.Format(Strings.S("entries_count_fmt"), Strings.Current.Digits(_dict.Count.ToString()));
        App.Main?.SetDictionaryBadge(_dirty ? _dirtyEdits : 0);
        ApplyFilter();
    }

    void ApplyFilter()
    {
        var f = FilterBox.Text; // case-sensitive substring, mirrors the GPUI app
        var rows = string.IsNullOrEmpty(f)
            ? _dict.Entries.Select(e => new DictRow(e.Key, e.Value))
            : _dict.Entries
                .Where(e => e.Key.Contains(f) || e.Value.Contains(f))
                .Select(e => new DictRow(e.Key, e.Value));
        var list = rows.ToList();
        _rows = list;
        RowsList.ItemsSource = list;
        bool hasRows = list.Count > 0;
        HeaderRow.Visibility = hasRows ? Visibility.Visible : Visibility.Collapsed;
        RowsList.Visibility = hasRows ? Visibility.Visible : Visibility.Collapsed;
        EmptyHint.Visibility = hasRows ? Visibility.Collapsed : Visibility.Visible;
        RebuildRailLabels();
        // Empty because of the filter vs empty because no words yet.
        bool filtered = !string.IsNullOrEmpty(f);
        if (filtered != _lastFilterShown)
        {
            _lastFilterShown = filtered;
            EmptyTitle.Text = filtered ? Strings.S("empty_filter") : Strings.S("empty_dict");
        }
    }

    void FilterBox_TextChanged(AutoSuggestBox sender, AutoSuggestBoxTextChangedEventArgs args) => ApplyFilter();

    // ---- annotated scrollbar rail ------------------------------------------

    /// Letter labels on the rail: one at the first row of each leading-
    /// character run. Offsets assume the uniform 40 px MinHeight row
    /// (StackLayout, no spacing) — a navigation aid, not a ruler.
    void RebuildRailLabels()
    {
        if (!RowsList.IsLoaded || RowsRail.Labels is null) return;
        RowsRail.Labels.Clear();
        string? run = null;
        for (int i = 0; i < _rows.Count; i++)
        {
            var ch = _rows[i].Key.Length > 0 ? _rows[i].Key[..1] : "";
            if (ch.Length > 0 && ch != run)
            {
                run = ch;
                RowsRail.Labels.Add(new AnnotatedScrollBarLabel(ch, i * 40.0));
            }
        }
    }

    void RowsRail_DetailLabel(AnnotatedScrollBar sender, AnnotatedScrollBarDetailLabelRequestedEventArgs args)
    {
        if (_rows.Count == 0) return;
        int index = (int)Math.Clamp(args.ScrollOffset / 40.0, 0, _rows.Count - 1);
        args.Content = _rows[index].Key;
    }

    // ---- row context menu ---------------------------------------------------

    void RowCopy_Click(object sender, RoutedEventArgs e)
    {
        if ((sender as FrameworkElement)?.DataContext is DictRow row)
        {
            var pkg = new DataPackage { RequestedOperation = DataPackageOperation.Copy };
            pkg.SetText(row.Value);
            Clipboard.SetContent(pkg);
        }
    }

    void RowDelete_Click(object sender, RoutedEventArgs e)
    {
        if ((sender as FrameworkElement)?.DataContext is DictRow row && _dict.Remove(row.Key))
            Stage();
    }

    // ---- add / delete -----------------------------------------------------------

    // Add runs through a ContentDialog (native Settings pattern for list
    // additions): the page stays free of always-visible inputs and the same
    // dialog serves Playground's "Teach this word" prefill.
    async void Add_Click(object sender, RoutedEventArgs e)
    {
        try
        {
            var added = await ShowAddDialogAsync(null, null);
            if (added is null) return;
            _dict.Upsert(added.Value.Key, added.Value.Value);
            Stage();
        }
        catch (Exception ex)
        {
            Report(ex);
        }
    }

    /// Last-resort report for the async void handlers: an exception escaping
    /// one is rethrown on the dispatcher and would take the process down
    /// (App.xaml.cs never marked it handled). The toast is the app's error
    /// surface; the log keeps the stack.
    void Report(Exception ex)
    {
        DebugLog.Append($"DictionaryPage: {ex}");
        App.Main?.Toast.ShowError(string.Format(Strings.S("msg_unexpected_error_fmt"), ex.Message));
    }

    async Task<(string Key, string Value)?> ShowAddDialogAsync(string? presetKey, string? presetValue)
    {
        var keyBox = new TextBox { PlaceholderText = Strings.S("ph_key"), Text = presetKey ?? "" };
        var valueBox = new TextBox
        {
            PlaceholderText = Strings.S("ph_value"),
            Text = presetValue ?? "",
            FontFamily = new Microsoft.UI.Xaml.Media.FontFamily("Nirmala UI"),
            Margin = new Thickness(0, 12, 0, 0),
        };
        var panel = new StackPanel { Spacing = 0 };
        panel.Children.Add(keyBox);
        panel.Children.Add(valueBox);
        var dialog = new ContentDialog
        {
            Title = Strings.S("btn_add"),
            Content = panel,
            PrimaryButtonText = Strings.S("btn_add"),
            CloseButtonText = Strings.S("btn_cancel"),
            DefaultButton = ContentDialogButton.Primary,
            XamlRoot = Content.XamlRoot,
        };
        if (await dialog.ShowAsync() != ContentDialogResult.Primary)
            return null;
        var key = keyBox.Text.Trim();
        var value = valueBox.Text.Trim();
        if (key.Length == 0 || value.Length == 0)
        {
            App.Main?.Toast.ShowError(Strings.S("msg_dict_key_value_required"));
            return null;
        }
        return (key, value);
    }

    void Delete_Click(object sender, RoutedEventArgs e)
    {
        if ((sender as Button)?.Tag is string key && _dict.Remove(key))
            Stage();
    }

    /// Called from Playground's "Teach this word": opens the add dialog
    /// prefilled with the conversion.
    public async void Teach(string key, string value)
    {
        try
        {
            var added = await ShowAddDialogAsync(key, value);
            if (added is null) return;
            _dict.Upsert(added.Value.Key, added.Value.Value);
            Stage();
        }
        catch (Exception ex)
        {
            Report(ex);
        }
    }

    // ---- discard / save -----------------------------------------------------------

    void Discard_Click(object sender, RoutedEventArgs e)
    {
        ReloadDict();
        App.Main?.Toast.ShowOk(Strings.S("dict_discarded"));
    }

    void Save_Click(object sender, RoutedEventArgs e)
    {
        try
        {
            // Save is atomic and reports a locked/denied target instead of
            // throwing - the old plain overwrite lost the toast and could
            // truncate the file.
            if (!_dict.Save())
            {
                App.Main?.Toast.ShowError(Strings.S("dict_save_failed"));
                return;
            }
            Reload.BumpSettingsVersion();
            _dirty = false;
            _dirtyEdits = 0;
            Refresh();
            App.Main?.Toast.ShowOk(Strings.S("msg_dict_saved"));
        }
        catch (Exception ex)
        {
            App.Main?.Toast.ShowError(string.Format(Strings.S("msg_save_error_fmt"), ex.Message));
        }
    }

    // ---- import / export ------------------------------------------------------------

    static Windows.Foundation.IAsyncOperation<Windows.Storage.StorageFile?> PickOpen()
    {
        var picker = new FileOpenPicker { SuggestedStartLocation = PickerLocationId.DocumentsLibrary };
        picker.FileTypeFilter.Add(".dict");
        picker.FileTypeFilter.Add(".txt");
        // Unpackaged apps must hand the picker their HWND.
        WinRT.Interop.InitializeWithWindow.Initialize(
            picker, WinRT.Interop.WindowNative.GetWindowHandle(App.Main!));
        return picker.PickSingleFileAsync();
    }

    static Windows.Foundation.IAsyncOperation<Windows.Storage.StorageFile?> PickSave()
    {
        var picker = new FileSavePicker
        {
            SuggestedStartLocation = PickerLocationId.DocumentsLibrary,
            SuggestedFileName = "user",
        };
        picker.FileTypeChoices.Add(Strings.S("picker_dict_type"), new List<string> { ".dict" });
        picker.FileTypeChoices.Add(Strings.S("picker_text_type"), new List<string> { ".txt" });
        WinRT.Interop.InitializeWithWindow.Initialize(
            picker, WinRT.Interop.WindowNative.GetWindowHandle(App.Main!));
        return picker.PickSaveFileAsync();
    }

    async void Import_Click(object sender, RoutedEventArgs e)
    {
        try
        {
            var file = await PickOpen();
            if (file is null) return;
            int added = _dict.ImportText(await Windows.Storage.FileIO.ReadTextAsync(file));
            Stage();
            App.Main?.Toast.ShowOk(string.Format(Strings.S("msg_imported_fmt"), Strings.Current.Digits(added.ToString())));
        }
        catch (Exception ex)
        {
            App.Main?.Toast.ShowError(string.Format(Strings.S("msg_import_error_fmt"), ex.Message));
        }
    }

    async void Export_Click(object sender, RoutedEventArgs e)
    {
        try
        {
            var file = await PickSave();
            if (file is null) return;
            await Windows.Storage.FileIO.WriteTextAsync(file, _dict.ToFileString());
            App.Main?.Toast.ShowOk(Strings.S("msg_dict_exported"));
        }
        catch (Exception ex)
        {
            App.Main?.Toast.ShowError(string.Format(Strings.S("msg_export_error_fmt"), ex.Message));
        }
    }

    void LearnToggle_Toggled(object sender, RoutedEventArgs e)
    {
        if (IsLoading) return;
        // Merged toggle: writes SaveCandidate + RestoreSavedCandidate together.
        AppState.Apply(o => o.SaveCandidate = LearnToggle.IsOn);
    }
}

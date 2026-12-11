using AvroKeyboardConfig.Core;
using AvroKeyboardConfig.Services;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;

namespace AvroKeyboardConfig.Pages;

public sealed partial class PlaygroundPage : SettingsPage
{
    // Mirror of shell.rs's recent list: committed words, newest first, cap 20.
    readonly List<string> _recent = new();
    string _lastInput = "";
    string _lastOutput = "";

    public PlaygroundPage()
    {
        InitializeComponent();
        ApplyStrings();
        RefreshRecent();
        WireShell(PageScroll, PageColumn);
        // The offline note starts open (XAML) — probe the engine so a working
        // shim doesn't show "Engine offline" before the first keystroke.
        ShowEngineState(ParserEngine.Translate("ami", AppState.Options) is not null);
    }

    /// Reflect the probe result on the note. Offline carries the real reason
    /// (ParserEngine.LastError) under the generic line: a shim that is present
    /// but unusable must not read the same as a missing one.
    void ShowEngineState(bool online)
    {
        EngineNote.IsOpen = !online;
        EngineNote.Message = online ? Strings.S("pg_engine_offline_detail") : OfflineDetail();
    }

    static string OfflineDetail()
    {
        string detail = Strings.S("pg_engine_offline_detail");
        return ParserEngine.LastError is { Length: > 0 } why ? $"{detail}\n{why}" : detail;
    }

    protected override void ApplyStrings()
    {
        PageTitle.Text = Strings.S("nav_playground");
        ClearAll.Content = Strings.S("btn_clear");
        EngineNote.Title = Strings.S("pg_engine_offline");
        EngineNote.Message = EngineNote.IsOpen
            ? OfflineDetail()
            : Strings.S("pg_engine_offline_detail");
        InputBox.PlaceholderText = Strings.S("ph_playground");
        OutputLabel.Text = Strings.S("pg_output");
        TeachBtn.Content = Strings.S("btn_teach");
        RecentHeader.Text = UiText.Section("recent_title");
        RecentEmptyTitle.Text = Strings.S("recent_empty_title");
        RecentEmptySub.Text = Strings.S("recent_empty_sub");
        ClearHistory.Content = Strings.S("btn_clear_history");
    }

    void InputBox_TextChanged(object sender, TextChangedEventArgs e)
    {
        var text = InputBox.Text;
        _lastInput = text;
        var result = ParserEngine.Translate(text, AppState.Options);
        if (result is null)
        {
            // Engine offline: preview as-is so the typography surface is real.
            OutputText.Text = text.Length > 0 ? text : "—";
            Candidates.ItemsSource = null;
            ShowEngineState(false);
            return;
        }
        ShowEngineState(true);
        _lastOutput = result.Output;
        OutputText.Text = result.Output.Length > 0 ? result.Output : "—";
        RenderCandidates(result.Candidates);
        if (text.EndsWith(' '))
        {
            // Commit boundary: the engine returns an empty conversion for a
            // trailing boundary space, so translate the trimmed WORD.
            var word = text.TrimEnd();
            var committed = word.Length > 0 ? ParserEngine.Translate(word, AppState.Options)?.Output : "";
            if (!string.IsNullOrEmpty(committed))
                CommitWord(committed);
            InputBox.Text = string.Empty;
        }
    }

    void RenderCandidates(List<string> candidates)
    {
        var buttons = new List<Control>();
        for (int i = 0; i < candidates.Count; i++)
        {
            string candidate = candidates[i];
            var pill = new Button
            {
                Content = $"{i + 1}. {candidate}",
                FontFamily = new FontFamily("Nirmala UI"),
                Padding = new Thickness(14, 5, 14, 5),
                CornerRadius = new CornerRadius(14),
                Tag = candidate,
            };
            pill.Click += (_, _) =>
            {
                OutputText.Text = candidate;
                _lastOutput = candidate;
                CommitWord(candidate);
                InputBox.Text = string.Empty;
            };
            buttons.Add(pill);
        }
        Candidates.ItemsSource = buttons;
    }

    void CommitWord(string word)
    {
        if (word.Length == 0) return;
        _recent.RemoveAll(w => w == word);
        _recent.Insert(0, word);
        if (_recent.Count > 20)
            _recent.RemoveRange(20, _recent.Count - 20);
        RefreshRecent();
    }

    void RefreshRecent()
    {
        RecentList.ItemsSource = _recent.ToList();
        bool has = _recent.Count > 0;
        RecentEmpty.Visibility = has ? Visibility.Collapsed : Visibility.Visible;
        ClearHistory.Visibility = has ? Visibility.Visible : Visibility.Collapsed;
    }

    void ClearAll_Click(object sender, RoutedEventArgs e)
    {
        InputBox.Text = string.Empty;
        OutputText.Text = "—";
        Candidates.ItemsSource = null;
    }

    void ClearHistory_Click(object sender, RoutedEventArgs e)
    {
        _recent.Clear();
        RefreshRecent();
    }

    void Teach_Click(object sender, RoutedEventArgs e)
    {
        var key = _lastInput.Trim();
        var value = _lastOutput.Trim();
        if (key.Length == 0 || value.Length == 0)
            return;
        DictionaryPage.Instance?.Teach(key, value);
        App.Main?.Navigate("dictionary");
    }
}

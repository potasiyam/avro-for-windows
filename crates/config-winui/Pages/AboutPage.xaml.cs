using System.Reflection;
using AvroKeyboardConfig.Core;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Windows.ApplicationModel.DataTransfer;

namespace AvroKeyboardConfig.Pages;

public sealed partial class AboutPage : Page
{
    // Assigning IsOn in Apply() raises Toggled; ignore that initial load so
    // only a real user change is persisted.
    bool _loading = true;
    DispatcherQueueTimer? _lastCheckTimer;
    // Own assembly version — data, but the hero prefix beside it is localized,
    // so ApplyStrings re-renders HeroVersion on a language flip.
    string _ownVersion = "unknown";
    // The host PE FileVersion string — full X.Y.Z-label.N (#105); the row
    // shows the running host's published full version instead when
    // available, so it is re-rendered on a language flip.
    string _hostPeVersion = "unknown";
    readonly Action _onLangChanged;

    public AboutPage()
    {
        InitializeComponent();
        _onLangChanged = () => DispatcherQueue.TryEnqueue(ApplyStrings);
        Apply();
        ApplyStrings();
        // This page is NOT cached (no NavigationCacheMode), so every visit
        // builds a new instance: the static LangChanged subscription must be
        // released on Unloaded or each visit leaks a handler that keeps the
        // dead page and its XAML tree alive. Loaded re-subscribes (and
        // refreshes the liveness snapshot it renders).
        Loaded += (_, _) =>
        {
            Strings.LangChanged -= _onLangChanged;
            Strings.LangChanged += _onLangChanged;
            RenderHostVersion();
        };
        Unloaded += (_, _) => Strings.LangChanged -= _onLangChanged;
    }

    void ApplyStrings()
    {
        UpdatesDescription.Text = Strings.S("about_updates_desc");
        HelperText.Text = Strings.S("about_helper");
        AutoChecksHeader.Text = UiText.Section(Strings.S("about_auto_checks_header"));
        AutoUpdatesTitle.Text = Strings.S("about_auto_title");
        AutoUpdatesSub.Text = Strings.S("about_auto_sub");
        AutomationProperties.SetName(CheckUpdatesToggle, Strings.S("about_auto_title"));
        HeroVersion.Text = Strings.S("about_version_prefix") + _ownVersion;
        RenderHostVersion();
        RefreshLastCheck();
    }

    /// #134: own + installed host/TIP versions from the PE VERSIONINFO of the
    /// real files. The registered DLL path is the ground truth; its folder also
    /// holds the host in the installed layout. A missing install degrades to
    /// "not installed" instead of throwing. Version strings are
    /// language-neutral data; the hero/last-check prefixes around them are
    /// localized (ApplyStrings re-renders both on a language flip).
    void Apply()
    {
        string own = typeof(AboutPage).Assembly
            .GetCustomAttribute<AssemblyFileVersionAttribute>()?.Version ?? "unknown";
        string? tipPath = Health.RegisteredDllPath();
        string baseDir = tipPath is not null
            ? Path.GetDirectoryName(tipPath) ?? AppContext.BaseDirectory
            : AppContext.BaseDirectory;
        string host = FileVersion(Path.Combine(baseDir, "AvroKeyboardHost.exe"));
        string tip = FileVersion(tipPath ?? Path.Combine(AppContext.BaseDirectory, "AvroKeyboard.dll"));

        _ownVersion = own;
        _hostPeVersion = host;
        AppVersionValue.Text = own;
        RenderHostVersion();
        TipVersionValue.Text = tip;
        CheckUpdatesToggle.IsOn = UpdateState.CheckUpdatesEnabled();
        _loading = false;
    }

    /// Host row (#6 follow-up): the running host's full build version
    /// (published to the shared registry key) when the host is alive, else
    /// the PE string; (base) suffix now only fires for a legacy
    /// numeric-only PE. Rendered by Apply/ApplyStrings and refreshed on
    /// Loaded - a host started/stopped while the page stays open is picked
    /// up the next time the page is shown.
    void RenderHostVersion()
    {
        // Liveness BEFORE the value read: checking afterwards could trust a
        // version published in the window between the read and the check.
        bool running = HostStatus.HostRunning();
        HostVersionValue.Text = HostStatus.HostVersionText(
            HostStatus.PublishedHostVersion(),
            _hostPeVersion,
            running,
            Strings.S("about_version_base_suffix"));
    }

    void RefreshLastCheck() => LastCheckValue.Text = Strings.S("about_last_check") + UpdateState.LastCheckText();

    void RefreshLastCheckAfterDelay()
    {
        _lastCheckTimer?.Stop();
        _lastCheckTimer = DispatcherQueue.CreateTimer();
        _lastCheckTimer.Interval = TimeSpan.FromSeconds(20);
        _lastCheckTimer.Tick += (_, _) =>
        {
            _lastCheckTimer.Stop();
            RefreshLastCheck();
        };
        _lastCheckTimer.Start();
    }

    static string FileVersion(string path)
    {
        if (!File.Exists(path)) return "not installed";
        string? v = System.Diagnostics.FileVersionInfo.GetVersionInfo(path).FileVersion;
        return string.IsNullOrEmpty(v) ? "unknown" : v;
    }

    /// Ask the running host to check now — it owns WinHttp, the balloon toast,
    /// and the registry result this page displays. No duplicate HTTP client.
    void CheckUpdates_Click(object sender, RoutedEventArgs e)
    {
        if (!UpdateState.RequestCheck())
        {
            App.Main?.Toast.ShowError(Strings.S("about_host_not_running"));
            return;
        }
        App.Main?.Toast.ShowSuccess(Strings.S("about_check_requested"));
        RefreshLastCheckAfterDelay();
    }

    /// Persist the shared REG_DWORD. The tray host re-reads it on its next
    /// scheduled wake (no restart needed) and skips the check when off.
    void CheckUpdatesToggle_Toggled(object sender, RoutedEventArgs e)
    {
        if (_loading) return;
        if (UpdateState.SetCheckUpdatesEnabled(CheckUpdatesToggle.IsOn))
            App.Main?.Toast.ShowSuccess(Strings.S("saved_generic"));
        else
            App.Main?.Toast.ShowError(Strings.S("about_update_save_failed"));
    }

    /// Copy one row's value. The Button.Tag selects the value; a toast confirms
    /// the copy (same pattern as the Home page's repair-command copy).
    void Copy_Click(object sender, RoutedEventArgs e)
    {
        if ((sender as Button)?.Tag is not string key) return;
        string value = key switch
        {
            "app" => AppVersionValue.Text,
            "host" => HostVersionValue.Text,
            "tip" => TipVersionValue.Text,
            _ => string.Empty,
        };
        if (string.IsNullOrEmpty(value)) return;
        var package = new DataPackage();
        package.SetText(value);
        Clipboard.SetContent(package);
        App.Main?.Toast.ShowOk(Strings.S("msg_version_copied"));
    }
}

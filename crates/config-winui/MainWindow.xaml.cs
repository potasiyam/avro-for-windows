using AvroKeyboardConfig.Core;
using AvroKeyboardConfig.Pages;
using AvroKeyboardConfig.Services;
using Microsoft.UI;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using System.Runtime.InteropServices;
using Windows.Graphics;
using Windows.UI;

namespace AvroKeyboardConfig;

public sealed partial class MainWindow : Window
{
    /// The toast surface every page uses (instant-apply "Saved." / errors).
    public Controls.ToastOverlay Toast => Toasts;

    /// Live "unsaved dictionary edits" dot on the nav item — an Ellipse,
    /// NOT an InfoBadge (an InfoBadge on a NavigationViewItem blanks the
    /// whole window).
    public void SetDictionaryBadge(int count)
    {
        DictDot.Visibility = count > 0 ? Visibility.Visible : Visibility.Collapsed;
    }

    /// Session-local theme mode (set by Home's picker; never persisted).
    public ThemeMode ThemeMode { get; private set; } = ThemeMode.System;


    [DllImport("user32.dll")]
    static extern uint GetDpiForWindow(IntPtr hWnd);

    static readonly (string Tag, Type Page)[] Pages =
    {
        ("home", typeof(HomePage)),
        ("troubleshoot", typeof(TroubleshootPage)),
        ("typing", typeof(TypingPage)),
        ("dictionary", typeof(DictionaryPage)),
        ("language", typeof(LanguagePage)),
        ("playground", typeof(PlaygroundPage)),
        ("about", typeof(AboutPage)),
    };

    public MainWindow()
    {
        InitializeComponent();
        // Title is owned by ApplyStrings() (window_title) - do not set it here.
        // Desktop acrylic behind the whole window; the content Frame's opaque
        // Mica-base fill makes the body read as Mica. Real per-region acrylic
        // needs WASDK 2.0's SystemBackdropElement — unavailable on 1.8.
        SystemBackdrop = new Microsoft.UI.Xaml.Media.DesktopAcrylicBackdrop();

        // Extend content over the caption area; native buttons, TitleBar drag regions.
        ExtendsContentIntoTitleBar = true;


        // Follow the OS theme at launch (shell.rs behavior; theme.rs twin).
        ApplyTheme(ThemeMode.System);

        ApplyStrings();
        Strings.LangChanged += () => DispatcherQueue.TryEnqueue(ApplyStrings);

        // AppState outcome toasts: the state layer raises, the shell shows.
        AppState.NotifyOk += m => DispatcherQueue.TryEnqueue(() => Toast.ShowOk(m));
        AppState.NotifyError += m => DispatcherQueue.TryEnqueue(() => Toast.ShowError(m));

        // Publish the pane-footer input state: pages are constructed while
        // App.Main is still null, so the initial value must come from here.
        SetFooterState(Persist.InputModeNow());

        ContentFrame.Navigate(typeof(HomePage));
        // By name, not MenuItems[0]: the nav order is a design choice that has
        // already changed once (#150) - the landing page must not follow it.
        NavHome.IsSelected = true;

        // GetDpiForWindow per the winui-design skill; the resize itself waits
        // for the first activation — resizing inside the ctor (before the XAML
        // island presents) leaves the window backdrop-only.
        var hwnd = Microsoft.UI.Win32Interop.GetWindowFromWindowId(AppWindow.Id);
        var scale = GetDpiForWindow(hwnd) / 96.0;
        // Minimum size like the real Settings app — the minimal pane breaks below it.
        if (AppWindow.Presenter is Microsoft.UI.Windowing.OverlappedPresenter presenter)
        {
            presenter.PreferredMinimumWidth = 420;
            presenter.PreferredMinimumHeight = 360;
        }
        bool sized = false;
        Activated += (_, _) =>
        {
            if (sized) return;
            sized = true;
            // AppWindow.Resize is a Win32-side call — it does not need the
            // XAML tree (a XamlRoot guard here would never pass: XamlRoot
            // stays null across early activations).
            AppWindow.Resize(new SizeInt32((int)(1160 * scale), (int)(760 * scale)));
        };

        // Minimal mode: the built-in pane-toggle button overlays the content's
        // top-left — inset the frame below it. The two-line footer fits only
        // the expanded pane, and only while it is OPEN: at wide widths the
        // hamburger collapses to the icon rail with DisplayMode still
        // Expanded and just IsPaneOpen flipping, so DisplayModeChanged alone
        // misses it (issue #97). All decisions live in NavPaneLayout.
        Nav.DisplayModeChanged += (_, _) => DispatcherQueue.TryEnqueue(ApplyPaneLayout);
        Nav.PaneOpening += (_, _) => DispatcherQueue.TryEnqueue(ApplyPaneLayout);
        Nav.PaneOpened += (_, _) => DispatcherQueue.TryEnqueue(ApplyPaneLayout);
        Nav.PaneClosing += (_, _) => DispatcherQueue.TryEnqueue(ApplyPaneLayout);
        Nav.PaneClosed += (_, _) => DispatcherQueue.TryEnqueue(ApplyPaneLayout);
        ApplyPaneLayout();

        // The NavigationView template's PaneTitleTextBlock is decorative
        // (we never set PaneTitle) but still surfaces in the UIA tree under
        // its raw internal name — hide it from accessibility (issue #103).
        Nav.Loaded += (_, _) => DispatcherQueue.TryEnqueue(HidePaneTitleFromAccessibility);
    }

    void HidePaneTitleFromAccessibility()
    {
        if (FindDescendantByName(Nav, "PaneTitleTextBlock") is UIElement title)
        {
            AutomationProperties.SetAccessibilityView(
                title, Microsoft.UI.Xaml.Automation.Peers.AccessibilityView.Content);
            // AccessibilityView.Content alone does not drop a leaf TextBlock
            // from the UIA control view; the pane title is always empty in
            // this app, so collapsing the empty element is layout-free and
            // removes it from the accessibility tree entirely.
            title.Visibility = Visibility.Collapsed;
        }
    }

    static DependencyObject? FindDescendantByName(DependencyObject root, string name)
    {
        int count = VisualTreeHelper.GetChildrenCount(root);
        for (int i = 0; i < count; i++)
        {
            var child = VisualTreeHelper.GetChild(root, i);
            if (child is FrameworkElement fe && fe.Name == name)
                return child;
            if (FindDescendantByName(child, name) is { } hit)
                return hit;
        }
        return null;
    }

    void ApplyPaneLayout()
    {
        var mode = Nav.DisplayMode switch
        {
            NavigationViewDisplayMode.Minimal => NavPaneMode.Minimal,
            NavigationViewDisplayMode.Compact => NavPaneMode.Compact,
            _ => NavPaneMode.Expanded,
        };
        var layout = NavPaneLayout.For(mode, Nav.IsPaneOpen);
        ContentFrame.Margin = layout.ContentTopInset > 0
            ? new Thickness(0, layout.ContentTopInset, 0, 0)
            : new Thickness(0);
        PaneFooterHost.Visibility = layout.FooterVisible
            ? Visibility.Visible
            : Visibility.Collapsed;
    }

    /// Re-apply every shell-level string (live en↔bn swap on the nav,
    /// title, footer). Row-level strings inside pages are wired per page.
    void ApplyStrings()
    {
        Title = Strings.S("window_title");
        AppTitleBar.Title = Strings.S("app_title");
        AppTitleBar.Subtitle = Strings.S("app_subtitle");
        NavHomeText.Text = Strings.S("nav_home");
        NavTroubleshootText.Text = Strings.S("nav_troubleshoot");
        NavTypingText.Text = Strings.S("nav_typing");
        NavDictionaryText.Text = Strings.S("nav_dictionary");
        NavLanguageText.Text = Strings.S("nav_language");
        NavPlaygroundText.Text = Strings.S("nav_playground");
        NavAboutText.Text = Strings.S("nav_about");
        // Explicit a11y names matching the visible labels (issue #103):
        // without these the Dictionary item (Grid content) surfaces to UIA
        // under its raw class name "NavigationViewItem".
        AutomationProperties.SetName(NavHome, Strings.S("nav_home"));
        AutomationProperties.SetName(NavTyping, Strings.S("nav_typing"));
        AutomationProperties.SetName(NavDictionary, Strings.S("nav_dictionary"));
        AutomationProperties.SetName(NavLanguage, Strings.S("nav_language"));
        AutomationProperties.SetName(NavPlayground, Strings.S("nav_playground"));
        AutomationProperties.SetName(NavAbout, Strings.S("nav_about"));
        // Footer: state text follows the last known input; the hint re-formats
        // for the current language (LanguagePage refreshes via RefreshFooterHint).
        RefreshFooterHint();
        SetFooterState(_banglaActive);
    }

    // The hint must reflect the PERSISTED hotkey: a machine with a captured
    // custom combo otherwise shows the Ctrl+F12 default until the Language
    // page is opened (2026-11-30 clean-machine click-through finding - the
    // registry carried Shift+K while the footer advertised Ctrl+F12).
    bool? _banglaActive = Persist.InputModeNow();
    // Field initializers cannot reference _banglaActive (CS0236), so the
    // first format re-reads InputModeNow - the same value until SetFooterState.
    string _footerHint = global::AvroKeyboardConfig.Core.FooterHint.For(CurrentCombo(), Persist.InputModeNow());

    static string CurrentCombo()
    {
        var (vkHex, modsDec) = Persist.LoadModeSwitchKey();
        var (vk, mods) = HotkeyFormat.Parse(vkHex, modsDec);
        return string.Join("+", HotkeyFormat.ComboParts(vk, mods));
    }

    /// Re-read the persisted combo and re-format the hint from the last known
    /// input mode (LanguagePage calls after a capture; SetFooterState after a
    /// mode change). Does not touch FooterState.
    public void RefreshFooterHint()
    {
        _footerHint = global::AvroKeyboardConfig.Core.FooterHint.For(CurrentCombo(), _banglaActive);
        FooterHint.Text = _footerHint;
    }

    /// Pane-footer state: green dot + input name (Home hero and the mode
    /// probes keep this current; null = unknown → neutral dot).
    public void SetFooterState(bool? banglaActive)
    {
        _banglaActive = banglaActive;
        if (banglaActive is true)
        {
            FooterDot.Fill = new SolidColorBrush(Colors.ForestGreen);
            FooterState.Text = Strings.S("footer_active");
        }
        else if (banglaActive is false)
        {
            FooterDot.Fill = new SolidColorBrush(Colors.Gray);
            FooterState.Text = Strings.S("english");
        }
        else
        {
            FooterDot.Fill = new SolidColorBrush(Colors.Gray);
            FooterState.Text = "—";
        }
        RefreshFooterHint();
    }

    public void ApplyTheme(ThemeMode mode)
    {
        ThemeMode = mode;
        AppTheme.Apply(Root, mode);

        // Caption buttons otherwise follow the app-level theme (Light),
        // leaving dark glyphs on a dark titlebar.
        bool dark = mode switch
        {
            ThemeMode.Dark => true,
            ThemeMode.Light => false,
            _ => !Persist.AppsUseLightTheme(),
        };
        var fg = dark ? Colors.White : Colors.Black;
        var hoverBg = dark
            ? Color.FromArgb(0x14, 0xFF, 0xFF, 0xFF)
            : Color.FromArgb(0x0A, 0x00, 0x00, 0x00);
        var tb = AppWindow.TitleBar;
        tb.ButtonBackgroundColor = Colors.Transparent;
        tb.ButtonInactiveBackgroundColor = Colors.Transparent;
        tb.ButtonForegroundColor = fg;
        tb.ButtonInactiveForegroundColor = fg;
        tb.ButtonHoverBackgroundColor = hoverBg;
        tb.ButtonHoverForegroundColor = fg;
        tb.ButtonPressedBackgroundColor = hoverBg;
        tb.ButtonPressedForegroundColor = fg;
    }

    public void Navigate(string tag)
    {
        var match = Pages.FirstOrDefault(p => p.Tag == tag);
        if (match.Page == ContentFrame.Content?.GetType())
            return; // already there
        if (match.Page is not null)
        {
            ContentFrame.Navigate(match.Page);
            SyncNavSelection(tag);
        }
    }

    void Nav_SelectionChanged(NavigationView sender, NavigationViewSelectionChangedEventArgs args)
    {
        if (args.SelectedItem is NavigationViewItem item && item.Tag is string tag)
            Navigate(tag);
    }

    void SyncNavSelection(string tag)
    {
        foreach (var item in Nav.MenuItems.OfType<NavigationViewItem>())
            item.IsSelected = (string?)item.Tag == tag;
    }
}

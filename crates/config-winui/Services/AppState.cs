using AvroKeyboardConfig.Core;

namespace AvroKeyboardConfig.Services;

/// Shared settings state (mirrors the GPUI app's SettingsState on the shell):
/// loaded once from the registry, mutated through instant-apply — every change
/// is saved + SettingsVersion-bumped immediately. UI-free by design: outcomes
/// surface through the Notify* events, which MainWindow turns into toasts.
public static class AppState
{
    public static EngineOptions Options { get; private set; } = Persist.LoadOptions();

    /// Raised after any successful apply / reload (pages re-read Options).
    public static event Action? OptionsChanged;

    /// User-visible outcome of an apply (okMessage / error).
    public static event Action<string>? NotifyOk;
    public static event Action<string>? NotifyError;

    /// Re-read everything from the registry (post-reset). Named distinctly so
    /// the Services.Reload class stays resolvable inside this class.
    public static void ReloadFromRegistry()
    {
        Options = Persist.LoadOptions();
        OptionsChanged?.Invoke();
    }

    /// Instant-apply: mutate, persist, bump the live-reload counter, notify.
    public static bool Apply(Action<EngineOptions> mutate, string okMessage = "Saved.")
    {
        mutate(Options);
        if (!Persist.Save(Options))
        {
            NotifyError?.Invoke("Could not write settings");
            return false;
        }
        Reload.BumpSettingsVersion();
        OptionsChanged?.Invoke();
        NotifyOk?.Invoke(okMessage);
        return true;
    }
}

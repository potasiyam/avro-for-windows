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

    /// Instant-apply: mutate a CLONE, persist it, and only then commit it as
    /// the live state + bump the live-reload counter + notify. A failed save
    /// leaves Options exactly as the registry has it (the old code mutated
    /// first, so the UI showed values that were never written).
    /// The default outcome text comes from the catalog so a Bangla UI never
    /// shows an English toast.
    public static bool Apply(Action<EngineOptions> mutate, string? okMessage = null)
    {
        var next = Options.Clone();
        mutate(next);
        if (!Persist.Save(next))
        {
            NotifyError?.Invoke(Strings.S("msg_setting_save_failed"));
            return false;
        }
        Options = next;
        Reload.BumpSettingsVersion();
        OptionsChanged?.Invoke();
        NotifyOk?.Invoke(okMessage ?? Strings.S("saved_generic"));
        return true;
    }
}

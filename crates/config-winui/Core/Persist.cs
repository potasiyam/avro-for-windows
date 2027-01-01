using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;
using Microsoft.Win32;

namespace AvroKeyboardConfig.Core;

/// 1:1 mirror of crates/config/src/persist.rs — same key names, same REG_SZ
/// "YES"/"NO" dialect, same Avro uRegistrySettings.pas defaults, so a value
/// saved here is read identically by the DLL's twin reader (tsf/settings.rs).
public static class Persist
{
    /// Settings hive (per-user). Must equal crates/tsf/settings.rs.
    public const string AppKey = @"Software\OmicronLab\AvroKeyboard";

    public const string KeyLatinPreedit = "LatinPreedit";
    public const string KeyTouchModePill = "TouchModePill";
    public const string KeyTouchModePillHiddenApps = "TouchModePillHiddenApps";
    public const string KeyTouchKeyboardAware = "TouchKeyboardAware";
    public const string KeyModeSwitchVk = "ModeSwitchVk";
    public const string KeyModeSwitchMods = "ModeSwitchMods";
    public const string DefaultModeSwitchVk = "0x7B";   // F12
    public const string DefaultModeSwitchMods = "2";    // Ctrl (TF_MOD/MOD share bit values)
    public const string KeyUiLang = "UiLang";
    public const string KeyLocaleTag = "LocaleTag";
    public const string KeyDebugLogging = "DebugLogging";

    // ---- primitives -------------------------------------------------------

    static string? GetString(string name)
    {
        using var key = Registry.CurrentUser.OpenSubKey(AppKey);
        return key?.GetValue(name) as string;
    }

    static bool WriteString(string name, string value)
    {
        using var key = Registry.CurrentUser.CreateSubKey(AppKey);
        if (key is null) return false;
        key.SetValue(name, value, RegistryValueKind.String);
        SettingsMirror.Sync(); // keep the AppContainer-readable mirror (#173) fresh
        return true;
    }

    static bool YesParse(Func<string, string?> get, string name, bool def) =>
        get(name)?.Trim().ToUpperInvariant() switch
        {
            "YES" or "TRUE" or "1" => true,
            "NO" or "FALSE" or "0" => false,
            _ => def, // absent/malformed -> Avro resets to default
        };

    static string Yes(bool v) => v ? "YES" : "NO";

    // ---- EngineOptions ----------------------------------------------------

    /// Parse options from any name→value source (the registry getter in
    /// production). Internal: the dialect tests drive this with in-memory
    /// dictionaries instead of the live hive.
    internal static EngineOptions OptionsFromGetter(Func<string, string?> get) => new()
    {
        EnableJoNukta = YesParse(get, "EnableJoNukta", false),
        PipeToDot = YesParse(get, "PipeToDot", true),
        Autocorrect = YesParse(get, "PhoneticAutoCorrect", true),
        PhoneticMode = GetString0(get, "PhoneticMode") switch
        {
            "DICT" => PhoneticMode.Dict,
            "CHAR" => PhoneticMode.Char,
            "ONLYCHAR" => PhoneticMode.OnlyChar,
            _ => PhoneticMode.Dict, // OUR default (classic reg default is CHAR)
        },
        OldStyleReph = YesParse(get, "OldStyleReph", true),
        VowelFormating = YesParse(get, "VowelFormating", true),
        AutomaticallyFixChandra = YesParse(get, "AutomaticallyFixChandra", true),
        NumpadBangla = YesParse(get, "NumPadBangla", true),
        FullOldStyleTyping = YesParse(get, "FullOldStyleTyping", false),
        ShowPrevWindow = YesParse(get, "ShowPrevWindow", true),
        TabBrowsing = YesParse(get, "TabBrowsing", true),
        FollowCaret = YesParse(get, "FollowCaretByDefault", true),
        SaveCandidate = YesParse(get, "SaveCandidate", true),
        SmartRank = YesParse(get, "SmartRank", false),
        // MERGED TOGGLE: absent/malformed -> inherits SaveCandidate.
        RestoreSavedCandidate = GetString0(get, "RestoreSavedCandidate") switch
        {
            "YES" or "TRUE" or "1" => true,
            "NO" or "FALSE" or "0" => false,
            _ => YesParse(get, "SaveCandidate", true),
        },
        Predict = YesParse(get, "Predict", false),
        FuzzyMatch = YesParse(get, "FuzzyMatch", false),
        WordCompletion = YesParse(get, "WordCompletion", false),
    };

    static string? GetString0(Func<string, string?> get, string name) =>
        get(name)?.Trim().ToUpperInvariant() is { Length: > 0 } v ? v : null;

    public static EngineOptions LoadOptions() => OptionsFromGetter(GetString);

    /// Write every EngineOptions value (REG_SZ YES/NO or the mode string).
    /// The caller bumps SettingsVersion afterwards (mirror of Rust: save and
    /// bump are separate; the UI calls both).
    public static bool Save(EngineOptions o)
    {
        try
        {
            using var key = Registry.CurrentUser.CreateSubKey(AppKey);
            if (key is null) return false;
            var saved = SaveOptions(o, (name, value) => key.SetValue(name, value, RegistryValueKind.String));
            if (saved) SettingsMirror.Sync(); // #173: refresh the AppContainer-readable mirror
            return saved;
        }
        catch
        {
            // A denied/locked hive must read as "not saved", never crash the
            // caller mid-apply (AppState only commits Options on true).
            return false;
        }
    }

    /// Every persisted option as (registry name, REG_SZ value) in write
    /// order. Internal: the save seam and the reset scoping share it.
    internal static IEnumerable<(string Name, string Value)> OptionPairs(EngineOptions o)
    {
        yield return ("EnableJoNukta", Yes(o.EnableJoNukta));
        yield return ("PipeToDot", Yes(o.PipeToDot));
        yield return ("PhoneticAutoCorrect", Yes(o.Autocorrect));
        yield return ("OldStyleReph", Yes(o.OldStyleReph));
        yield return ("VowelFormating", Yes(o.VowelFormating));
        yield return ("AutomaticallyFixChandra", Yes(o.AutomaticallyFixChandra));
        yield return ("NumPadBangla", Yes(o.NumpadBangla));
        yield return ("FullOldStyleTyping", Yes(o.FullOldStyleTyping));
        yield return ("ShowPrevWindow", Yes(o.ShowPrevWindow));
        yield return ("TabBrowsing", Yes(o.TabBrowsing));
        yield return ("FollowCaretByDefault", Yes(o.FollowCaret));
        yield return ("SaveCandidate", Yes(o.SaveCandidate));
        yield return ("SmartRank", Yes(o.SmartRank));
        // MERGED TOGGLE: one GUI switch (bound to SaveCandidate) writes BOTH keys.
        yield return ("RestoreSavedCandidate", Yes(o.SaveCandidate));
        yield return ("Predict", Yes(o.Predict));
        yield return ("FuzzyMatch", Yes(o.FuzzyMatch));
        yield return ("WordCompletion", Yes(o.WordCompletion));
        yield return ("PhoneticMode", o.PhoneticMode switch
        {
            PhoneticMode.Dict => "DICT",
            PhoneticMode.Char => "CHAR",
            _ => "ONLYCHAR",
        });
    }

    /// Write every option through <paramref name="write"/>; a failing write is
    /// reported as false but the remaining values are still attempted (mirror
    /// of persist.rs::save's record_write). Internal: the tests drive it with
    /// a throwing writer instead of the live hive.
    internal static bool SaveOptions(EngineOptions o, Action<string, string> write)
    {
        bool ok = true;
        foreach (var (name, value) in OptionPairs(o))
        {
            try { write(name, value); }
            catch { ok = false; }
        }
        return ok;
    }

    /// Clone, mutate the clone, and commit it only when the save succeeded: a
    /// failed save returns <paramref name="current"/> untouched, so callers
    /// never show values the registry does not hold. The save delegate is the
    /// seam tests inject a failure through.
    public static bool TryApply(
        EngineOptions current,
        Action<EngineOptions> mutate,
        Func<EngineOptions, bool> save,
        out EngineOptions next)
    {
        var draft = current.Clone();
        mutate(draft);
        if (!save(draft))
        {
            next = current;
            return false;
        }
        next = draft;
        return true;
    }

    // ---- UI language / theme / locale --------------------------------------

    public static Lang LoadUiLang() =>
        GetString(KeyUiLang) is { } tag ? LangExtensions.FromTag(tag) : Lang.En;

    public static bool SaveUiLang(Lang lang) => WriteString(KeyUiLang, lang.Tag());

    /// OS app-theme (system apps); absent = light. Read-only.
    public static bool AppsUseLightTheme()
    {
        using var key = Registry.CurrentUser.OpenSubKey(
            @"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
        return ParseAppsUseLightTheme(key?.GetValue("AppsUseLightTheme"));
    }

    /// REG_DWORD 1/0; absent or non-numeric → light (the system default).
    /// Internal: pure, unit-tested.
    internal static bool ParseAppsUseLightTheme(object? raw) => raw is int v ? v != 0 : true;

    public static string LoadLocaleTag() =>
        GetString(KeyLocaleTag)?.Trim().Equals("bn-IN", StringComparison.OrdinalIgnoreCase) == true
            ? "bn-IN" : "bn-BD";

    public static bool SaveLocaleTag(string tag) => WriteString(KeyLocaleTag, tag);

    /// Opt-in diagnostics (release gate #66): the SAME `DebugLogging` value the
    /// DLL and host read. Read-only here - the settings app never writes it.
    public static bool LoadDebugLogging() => DebugLoggingFromGetter(GetString);

    /// Internal: pure getter twin of tsf/settings.rs debug_logging_from_getter
    /// (tested with in-memory dictionaries, never the live hive).
    internal static bool DebugLoggingFromGetter(Func<string, string?> get) =>
        DebugLog.EnabledFromValue(get(KeyDebugLogging));

    /// Tray-mode mirror: DLL-published OPENCLOSE state (1 = Bangla). null = never published.
    public static bool? ModeOpen()
    {
        using var key = Registry.CurrentUser.OpenSubKey(AppKey);
        return ParseModeOpen(key?.GetValue("ModeOpen"));
    }

    /// The one default for "is Bangla mode on": an unreadable mirror means
    /// Bangla (the product's input method), shared by every caller.
    public static bool ModeOpenOrBangla() => ModeOpen() ?? true;

    /// REG_DWORD 1/0; absent or non-numeric → null (the DLL has never
    /// published). Internal: pure, unit-tested.
    internal static bool? ParseModeOpen(object? raw) => raw is int v ? v != 0 : null;

    // ---- per-thread composed mode (#148) ------------------------------------
    // The TIP publishes what the NEXT keystroke on a thread would produce as
    // ModeOpen.<tid> on every transition and clears it on Deactivate (the
    // writer is tsf/settings.rs::publish_composed_mode; the Rust reader is
    // config/persist.rs::composed_mode_value_name - one contract, two sides).

    /// Value name the TSF service publishes per thread. Internal: pinned
    /// against the Rust writer contract by the same test vector on both
    /// sides (0xDEAD_BEEF = 3735928559).
    internal static string ComposedModeValueName(uint tid) => $"ModeOpen.{tid}";

    [DllImport("kernel32.dll")]
    private static extern uint GetCurrentThreadId();

    /// Internal: pure, unit-tested against in-memory dictionaries - never
    /// the live hive.
    internal static bool? ComposedModeFromGetter(Func<string, object?> get, uint tid) =>
        ParseModeOpen(get(ComposedModeValueName(tid)));

    /// This app's own UI thread published composed mode: what typing HERE
    /// would produce. The TIP publishes it when this thread activates (gets
    /// focus) and prunes it on Deactivate; null when this thread never
    /// hosted the TIP.
    public static bool? ComposedModeForCurrentThread()
    {
        using var key = Registry.CurrentUser.OpenSubKey(AppKey);
        return ParseModeOpen(key?.GetValue(ComposedModeValueName(GetCurrentThreadId())));
    }

    /// The footer's input-mode truth (#148): this thread's composed value
    /// when the TIP hosts it (a password field in another app can no longer
    /// overwrite what the footer shows), else the legacy scalar mirror.
    /// Internal: pure, unit-tested.
    internal static bool? InputModeFromGetter(Func<string, object?> get, uint tid) =>
        ComposedModeFromGetter(get, tid) ?? ParseModeOpen(get("ModeOpen"));

    /// Live-hive twin of InputModeFromGetter for the current UI thread.
    public static bool? InputModeNow() => ComposedModeForCurrentThread() ?? ModeOpen();

    // ---- Latin preedit / hotkey / touch pill --------------------------------

    public static bool LoadLatinPreedit() => YesParse(GetString, KeyLatinPreedit, false);

    public static bool SaveLatinPreedit(bool latin) => WriteString(KeyLatinPreedit, Yes(latin));

    /// #133 Ruling C: the floating touch mode pill near the candidate strip —
    /// default ON per the ruling; TouchModePill is the opt-out. The DLL
    /// polls SettingsVersion per keystroke, so a flip applies live.
    public static bool LoadTouchModePill() => TouchPillFromGetter(GetString);

    /// Internal getter-based twin of tsf/settings.rs touch_pill_from_getter
    /// (tested pure, never against the live hive).
    internal static bool TouchPillFromGetter(Func<string, string?> get) =>
        YesParse(get, KeyTouchModePill, true);

    public static bool SaveTouchModePill(bool on) => WriteString(KeyTouchModePill, Yes(on));

    /// Per-app pill opt-out: the exe file names where the pill is hidden
    /// (comma-separated REG_SZ, matched case-insensitively). Absent = none.
    /// The DLL reads the same value (tsf/settings.rs).
    public static List<string> LoadTouchModePillHiddenApps() =>
        ParsePillHiddenApps(GetString(KeyTouchModePillHiddenApps));

    /// Internal getter-based twin of tsf/settings.rs
    /// pill_hidden_apps_from_raw (tested pure, never against the live hive).
    /// Divergence by design: this side lowercases with ToLowerInvariant
    /// (Unicode-aware) while the Rust twin uses to_ascii_lowercase, which the
    /// Rust side documents as an accepted non-ASCII exe-name limitation.
    internal static List<string> ParsePillHiddenApps(string? raw) =>
        (raw ?? string.Empty)
            .Split(',')
            .Select(s => s.Trim().ToLowerInvariant())
            .Where(s => s.Length > 0)
            .ToList();

    /// Replace the list; an empty list DELETES the value (absent = default).
    public static bool SaveTouchModePillHiddenApps(IEnumerable<string> apps)
    {
        var list = apps
            .Select(a => a.Trim().ToLowerInvariant())
            .Where(a => a.Length > 0)
            .Distinct()
            .OrderBy(a => a, StringComparer.Ordinal)
            .ToList();
        using var key = Registry.CurrentUser.CreateSubKey(AppKey);
        if (key is null) return false;
        if (list.Count == 0)
        {
            key.DeleteValue(KeyTouchModePillHiddenApps, throwOnMissingValue: false);
            SettingsMirror.Sync();
            return true;
        }
        key.SetValue(KeyTouchModePillHiddenApps, string.Join(",", list), RegistryValueKind.String);
        SettingsMirror.Sync();
        return true;
    }

    /// Drop one app from the opt-out list (the language page's remove).
    public static bool RemoveTouchModePillHiddenApp(string app)
    {
        var apps = LoadTouchModePillHiddenApps();
        if (apps.RemoveAll(a => string.Equals(a, app, StringComparison.OrdinalIgnoreCase)) == 0)
            return true; // already absent
        return SaveTouchModePillHiddenApps(apps);
    }

    /// #188: show the touch-keyboard state as a tray-menu checkmark.
    /// Default off; the host re-reads it every time the menu opens.
    public static bool LoadTouchKeyboardAware() => TouchKeyboardAwareFromGetter(GetString(KeyTouchKeyboardAware));

    /// Internal pure twin of persist.rs::touch_keyboard_aware_from_getter
    /// (absent/garbage → false; YES/TRUE/1 → true). Tested pure, never
    /// against the live hive.
    internal static bool TouchKeyboardAwareFromGetter(string? raw) =>
        raw?.Trim().ToUpperInvariant() switch
        {
            "YES" or "TRUE" or "1" => true,
            _ => false,
        };

    /// No version bump, no host signal: the host re-reads this value on
    /// every tray menu open, so nothing else needs to be told.
    public static bool SaveTouchKeyboardAware(bool on) => WriteString(KeyTouchKeyboardAware, Yes(on));

    /// (vk_hex, mods_decimal); falls back to Ctrl+F12 when absent/empty.
    public static (string Vk, string Mods) LoadModeSwitchKey() =>
        NormalizeModeSwitchKey(GetString(KeyModeSwitchVk), GetString(KeyModeSwitchMods));

    /// Fallback rule for the hotkey pair: absent/empty → Ctrl+F12 default
    /// (uRegistrySettings.pas). Internal: pure, unit-tested.
    internal static (string Vk, string Mods) NormalizeModeSwitchKey(string? vk, string? mods)
    {
        var v = vk?.Trim();
        var m = mods?.Trim();
        return (
            string.IsNullOrEmpty(v) ? DefaultModeSwitchVk : v!,
            string.IsNullOrEmpty(m) ? DefaultModeSwitchMods : m!);
    }

    /// Persist the hotkey. A successful save bumps SettingsVersion and wakes
    /// the host (mirrors persist.rs::save_mode_switch_key): the host registers
    /// the global hotkey once at startup and re-reads this pair only on that
    /// signal, so without the bump the OLD combo keeps toggling.
    public static bool SaveModeSwitchKey(string vk, string mods)
    {
        if (!WriteString(KeyModeSwitchVk, vk) || !WriteString(KeyModeSwitchMods, mods))
            return false;
        Reload.BumpSettingsVersion();
        return true;
    }

    // ---- reset --------------------------------------------------------------

    /// Values the running host and TIP publish into the settings hive. A
    /// reset keeps them: the host re-publishes BadgeHwnd/HostVersion only on
    /// its next settings event (host main.rs load_combo) and the DLL writes
    /// ModeOpen per mode switch, so deleting them leaves the tray badge, the
    /// About host row and the input-mode mirror dead until then.
    internal static readonly string[] HostPublishedValues = { "BadgeHwnd", "HostVersion", "ModeOpen", "ModeSwitchHotkeyStatus" };

    /// The value names a reset deletes: everything present except the
    /// host-published mirror. Internal: pure, unit-tested against a fake list.
    internal static List<string> ValuesToReset(IEnumerable<string> present) =>
        present.Where(n => !HostPublishedValues.Contains(n, StringComparer.OrdinalIgnoreCase)).ToList();

    /// Armed Reset: delete the settings-owned values (the host-published
    /// mirror stays), rewrite defaults, keep SettingsVersion monotonic (the
    /// delete wipes it - restore prev+1; the caller's later bump then writes
    /// prev+2).
    public static bool ResetAll()
    {
        uint prevVersion = Reload.SettingsVersion();
        try
        {
            using (var key = Registry.CurrentUser.CreateSubKey(AppKey))
            {
                if (key is null) return false;
                foreach (var name in ValuesToReset(key.GetValueNames()))
                    key.DeleteValue(name, throwOnMissingValue: false);
                // No host data lives in subkeys today; a legacy subtree from
                // classic Avro is still reset.
                foreach (var sub in key.GetSubKeyNames())
                    key.DeleteSubKeyTree(sub, throwOnMissingSubKey: false);
            }
            if (!Save(new EngineOptions())) return false;
            using var defaults = Registry.CurrentUser.CreateSubKey(AppKey);
            if (defaults is null) return false;
            defaults.SetValue(Reload.SettingsVersionValue, unchecked(prevVersion + 1), RegistryValueKind.DWord);
            SettingsMirror.Sync(); // #173: the reset is a save too
            return true;
        }
        catch
        {
            return false; // same failure contract as before, without the crash
        }
    }

    // ---- Start with Windows (HKCU Run) --------------------------------------
    // The Run entry belongs to the HOST (tray + hotkey); the settings app
    // opens from its tray menu. Twin of crates/config/src/persist.rs.

    const string RunKey = @"Software\Microsoft\Windows\CurrentVersion\Run";
    const string RunValue = "AvroKeyboardHost";
    const string LegacyRunValue = "AvroKeyboardConfig";
    const string StartupChoiceValue = "StartWithWindows";

    /// The host exe that auto-starts: itself when running as the host,
    /// otherwise AvroKeyboardHost.exe beside the settings exe's folder.
    /// Null when that path does not exist - a dev tree or the legacy
    /// sibling layout would otherwise register a non-existent exe.
    static string? HostExe()
    {
        var exe = Environment.ProcessPath;
        if (exe is null) return null;
        var host = Path.GetFileName(exe).Equals("AvroKeyboardHost.exe", StringComparison.OrdinalIgnoreCase)
            ? exe
            : Path.Combine(Path.GetDirectoryName(Path.GetDirectoryName(exe) ?? exe) ?? exe, "AvroKeyboardHost.exe");
        return File.Exists(host) ? host : null;
    }

    /// Whether `exe` lives under an ARP InstallLocation - separator- and
    /// case-insensitive. Internal: pure, unit-tested. Twin of the Rust
    /// `under_install_location`. A prefix test, not an identity test: it
    /// assumes nothing else runs from inside INSTALLFOLDER.
    internal static bool PathUnder(string exe, string location)
    {
        var loc = location.Replace('/', '\\').TrimEnd('\\');
        if (loc.Length == 0) return false;
        return exe.Replace('/', '\\').StartsWith(loc + "\\", StringComparison.OrdinalIgnoreCase);
    }

    /// Whether this host exe is the one the MSI installed (it sits under the
    /// InstallLocation of an Avro entry in Add/Remove Programs). Twin of the
    /// Rust `is_installed_host`: a build output, QA export or sandbox copy is
    /// NOT installed and must never register itself for sign-in. Per-machine
    /// is the only supported install scope (a per-user install cannot
    /// register the TIP), so only HKLM is probed.
    static bool IsInstalledHost(string exe)
    {
        try
        {
            // Registry64: the MSI is x64/arm64 and writes its ARP entry into
            // the 64-bit view; a 32-bit reader would look in Wow6432Node.
            using var machine = RegistryKey.OpenBaseKey(RegistryHive.LocalMachine, RegistryView.Registry64);
            using var root = machine.OpenSubKey(
                @"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall");
            if (root is null) return false;
            foreach (var name in root.GetSubKeyNames())
            {
                using var sub = root.OpenSubKey(name);
                if (sub?.GetValue("DisplayName") is not string display) continue;
                if (!display.StartsWith("Avro Keyboard", StringComparison.OrdinalIgnoreCase)) continue;
                if (sub.GetValue("InstallLocation") is string loc && PathUnder(exe, loc)) return true;
            }
        }
        catch { }
        return false;
    }

    /// The Run value data for `exe`: the path QUOTED (an unquoted path with
    /// spaces is the classic Run-key mis-parse vector). Twin of run_value_for.
    internal static string RunValueFor(string exe) => "\"" + exe + "\"";

    /// The exe a stored Run value names: NUL padding, surrounding whitespace
    /// and one pair of surrounding quotes are dropped (older builds wrote the
    /// path unquoted, so both spellings must match).
    internal static string RunValueTarget(string raw)
    {
        var v = raw.TrimEnd('\0').Trim();
        return v.Length >= 2 && v[0] == '"' && v[^1] == '"' ? v[1..^1] : v;
    }

    /// Whether the Run entry currently points at the host (what the toggle shows).
    public static bool StartsWithWindows()
    {
        using var key = Registry.CurrentUser.OpenSubKey(RunKey);
        if (key?.GetValue(RunValue) is string v && HostExe() is string exe)
            return RunValueTarget(v).Equals(exe, StringComparison.OrdinalIgnoreCase);
        return false;
    }

    /// Record the choice (default on; "0" = opted out) and sync the Run entry.
    /// Only the INSTALLED host manages the entry (twin of the Rust
    /// `sync_startup_entry`): any other build never writes itself into Run -
    /// it only honors an opt-out for an entry that already points at its own
    /// exe.
    public static bool SetStartsWithWindows(bool on)
    {
        using var app = Registry.CurrentUser.CreateSubKey(AppKey);
        if (app is not null)
        {
            app.SetValue(StartupChoiceValue, on ? "1" : "0", RegistryValueKind.String);
            // #173: every hive write refreshes the AppContainer-readable
            // mirror, or a UWP host would keep reading the old choice.
            SettingsMirror.Sync();
        }
        var exe = HostExe();
        if (exe is null || !IsInstalledHost(exe))
        {
            // Not the installed host: never write the entry. Toggling OFF still
            // removes an entry that names this very exe; toggling ON records
            // the choice but cannot make a non-installed tree auto-start.
            if (!on && exe is not null)
            {
                using var stale = Registry.CurrentUser.OpenSubKey(RunKey, writable: true);
                if (stale?.GetValue(RunValue) is string v
                    && RunValueTarget(v).Equals(exe, StringComparison.OrdinalIgnoreCase))
                    try { stale.DeleteValue(RunValue, throwOnMissingValue: false); } catch { }
            }
            return true;
        }
        using var key = Registry.CurrentUser.CreateSubKey(RunKey);
        if (key is null) return false;
        try { key.DeleteValue(LegacyRunValue, throwOnMissingValue: false); } catch { }
        if (on)
        {
            key.SetValue(RunValue, RunValueFor(exe), RegistryValueKind.String);
            return true;
        }
        try { key.DeleteValue(RunValue, throwOnMissingValue: false); return true; }
        catch { return !StartsWithWindows(); }
    }

    // ---- per-app input (the OS switch, not Avro state) -----------------------

    const string PerAppMaskKey = @"Control Panel\Desktop";
    const string PerAppMaskValue = "UserPreferencesMask";
    const int PerAppByte = 4;
    const byte PerAppBit = 0x80;

    public static bool? PerAppInput()
    {
        using var key = Registry.CurrentUser.OpenSubKey(PerAppMaskKey);
        return ParsePerAppInput(key?.GetValue(PerAppMaskValue) as byte[]);
    }

    /// UserPreferencesMask byte 4, bit 0x80 — "let each app window use a
    /// different input method". Absent or short mask → null (unreadable).
    /// Internal: pure, unit-tested.
    internal static bool? ParsePerAppInput(byte[]? mask) =>
        mask is null || mask.Length <= PerAppByte ? null : (mask[PerAppByte] & PerAppBit) != 0;

    /// Primary path: the OS-canonical cmdlet (moves persisted bit AND live
    /// session together). Fallback: read-modify-write of the single bit plus a
    /// WM_SETTINGCHANGE broadcast nudge.
    ///
    /// Async because the cmdlet wait is up to 15 s: a UI-thread caller must
    /// await this instead of freezing the window. The registry fallback is a
    /// fast read-modify-write, so it stays on the calling thread.
    public static async Task<bool> SetPerAppInputAsync(bool on)
    {
        if (await Task.Run(() => PushPerAppViaCmdlet(on)))
            return true;
        return SetPerAppInputRegistry(on);
    }

    static bool SetPerAppInputRegistry(bool on)
    {
        using var key = Registry.CurrentUser.CreateSubKey(PerAppMaskKey);
        if (key?.GetValue(PerAppMaskValue) is not byte[] current || current.Length <= PerAppByte)
            return false;
        var mask = (byte[])current.Clone();
        byte before = mask[PerAppByte];
        if (on) mask[PerAppByte] |= PerAppBit;
        else mask[PerAppByte] &= unchecked((byte)~PerAppBit);
        if (mask[PerAppByte] == before)
            return true; // already in the desired state — no write
        key.SetValue(PerAppMaskValue, mask, RegistryValueKind.Binary);
        NativeMethods.BroadcastSettingChange();
        return true;
    }

    /// Path tail of Windows PowerShell under %SystemRoot% — a bare
    /// "powershell.exe" would be resolved through the inherited CWD.
    internal const string PowerShellRelativePath =
        @"System32\WindowsPowerShell\v1.0\powershell.exe";

    /// Full path to Windows PowerShell under <paramref name="systemRoot"/>,
    /// or null when that file is absent (trimmed/Nano-server image, or a
    /// 32-bit process where System32 is redirected to a SysWOW64 tree that
    /// has no WindowsPowerShell). Null is not fatal: SetPerAppInputAsync
    /// falls back to the registry read-modify-write path. Pure for the tests.
    internal static string? ResolvePowerShellPath(string? systemRoot, Func<string, bool> fileExists)
    {
        if (string.IsNullOrEmpty(systemRoot)) return null;
        string path = Path.Combine(systemRoot, "System32", "WindowsPowerShell", "v1.0", "powershell.exe");
        return fileExists(path) ? path : null;
    }

    static bool PushPerAppViaCmdlet(bool on)
    {
        try
        {
            string? systemRoot = Environment.GetEnvironmentVariable("SystemRoot");
            if (string.IsNullOrEmpty(systemRoot))
                systemRoot = Environment.GetFolderPath(Environment.SpecialFolder.Windows);
            string? powershell = ResolvePowerShellPath(systemRoot, File.Exists);
            if (powershell is null) return false;
            var psi = new ProcessStartInfo(powershell,
                $"-NoProfile -NonInteractive -WindowStyle Hidden -Command \"Set-WinLanguageBarOption -UseLegacySwitchMode{(on ? "" : ":$false")}\"")
            {
                CreateNoWindow = true,
                UseShellExecute = false,
                WorkingDirectory = Path.GetDirectoryName(powershell)!,
            };
            using var p = Process.Start(psi);
            return p is not null && p.WaitForExit(15000) && p.ExitCode == 0;
        }
        catch { return false; }
    }
}

internal static partial class NativeMethods
{
    // Reload.cs owns the event P/Invokes; the broadcast lives here (persist's
    // fallback write path). SendMessageTimeoutW: a hung top-level window must
    // not hang the settings app.
    [DllImport("user32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    static extern IntPtr SendMessageTimeoutW(
        IntPtr hwnd, uint msg, UIntPtr wParam, IntPtr lParam,
        uint flags, uint timeout, out IntPtr result);

    const uint WM_SETTINGCHANGE = 0x001A;
    const uint SMTO_ABORTIFHUNG = 0x0002;
    static readonly IntPtr HwndBroadcast = unchecked((IntPtr)0xFFFF);

    public static void BroadcastSettingChange()
    {
        _ = SendMessageTimeoutW(HwndBroadcast, WM_SETTINGCHANGE, UIntPtr.Zero, IntPtr.Zero,
            SMTO_ABORTIFHUNG, 2000, out _);
    }
}

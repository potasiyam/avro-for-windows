using Microsoft.Win32;

namespace AvroKeyboardConfig.Core;

/// Mirror of crates/config/src/health.rs — the install-layer probes shown on
/// the Home page. Launch/on-demand snapshots only (never polled).
public static class Health
{
    public enum Status { Ok, Warn, Fail, Unknown }
    public enum Kind { Registration, InputList, ActiveInput, Dictionary, UserDict }

    public sealed record Probe(Kind Kind, Status Status, string Title, string Detail);

    public const string TipClsid = "{48E0917F-240B-4786-B6DF-9C20736E73E8}";
    public const string TipProfile = "{9A808248-44DC-43D6-B384-0005C5626714}";

    /// The registered TIP DLL path (HKLM CLSID InprocServer32), or null.
    public static string? RegisteredDllPath()
    {
        using var key = Registry.LocalMachine.OpenSubKey(
            $@"SOFTWARE\Classes\CLSID\{TipClsid}\InprocServer32");
        return (key?.GetValue(null) as string)?.TrimEnd('\0');
    }

    public static List<Probe> RunAll(string localeTag)
    {
        return new List<Probe>
        {
            ProbeRegistration(),
            ProbeInputList(localeTag),
            ProbeActiveInput(),
            ProbeDictionary(),
            ProbeUserDict(),
        };
    }

    static Probe ProbeRegistration()
    {
        var path = RegisteredDllPath();
        if (path is null)
            return new Probe(Kind.Registration, Status.Fail, "Registration",
                "TIP not registered (HKLM CLSID missing)");
        return File.Exists(path)
            ? new Probe(Kind.Registration, Status.Ok, "Registration", path)
            : new Probe(Kind.Registration, Status.Fail, "Registration", path);
    }

    /// The profile-key langid half: bn-IN entries live under 0445, bn-BD
    /// under 0845 (input_list.rs convention). Internal: pure, unit-tested.
    internal static string LangidHexFor(string localeTag) =>
        localeTag == "bn-IN" ? "0445" : "0845";

    /// The per-user language-list DWORD is the real "selectable" signal
    /// (input_list.rs::tip_enabled_for_user); the CTF\TIP enable key can lie.
    static Probe ProbeInputList(string localeTag)
    {
        string valueName = $"{LangidHexFor(localeTag)}:{TipClsid}{TipProfile}";
        using var key = Registry.CurrentUser.OpenSubKey(
            $@"Control Panel\International\User Profile\{localeTag}");
        var enabled = key?.GetValue(valueName) is int v && v == 1;
        return new Probe(Kind.InputList,
            enabled ? Status.Ok : Status.Fail,
            "Input list",
            enabled ? "Enabled for this user" : valueName);
    }

    /// Snapshot, deliberately NOT live: computed at probe time only — the
    /// tray badge is the real-time active-input indicator. Shape of
    /// health.rs::session_row.
    static Probe ProbeActiveInput()
    {
        return SwitchInterop.ActiveTipIsAvro() switch
        {
            true => new Probe(Kind.ActiveInput, Status.Ok, "Active input",
                "Avro is the active input."),
            false => new Probe(Kind.ActiveInput, Status.Fail, "Active input",
                "Another input is active."),
            _ => new Probe(Kind.ActiveInput, Status.Unknown, "Active input",
                "Cannot read session input."),
        };
    }

    /// Walk up from <paramref name="startDir"/> looking for Database.db3 —
    /// directly in a folder or in its data\ subfolder, up to 4 parents
    /// (paths.rs resolves <exe>\data\<file> for the installed layout; the dev
    /// tree keeps the payload in a repo-level data\). Public: pure FS walk,
    /// unit-tested against temp trees.
    public static string? FindDatabase(string startDir)
    {
        string? found = null;
        var d = new DirectoryInfo(startDir);
        for (int i = 0; i < 4 && d is not null && found is null; i++, d = d.Parent)
        {
            foreach (var candidate in new[]
            {
                Path.Combine(d.FullName, "Database.db3"),
                Path.Combine(d.FullName, "data", "Database.db3"),
            })
                if (File.Exists(candidate)) { found = candidate; break; }
        }
        return found;
    }

    static Probe ProbeDictionary()
    {
        var dll = RegisteredDllPath();
        var found = dll is null ? null : FindDatabase(Path.GetDirectoryName(dll)!);
        if (found is null)
            return new Probe(Kind.Dictionary, Status.Fail, "Dictionary", "Database.db3 not found");
        var len = new FileInfo(found).Length;
        return len > 0
            ? new Probe(Kind.Dictionary, Status.Ok, "Dictionary", found)
            : new Probe(Kind.Dictionary, Status.Fail, "Dictionary", $"{found} (0 bytes)");
    }

    static Probe ProbeUserDict()
    {
        var path = UserDict.DefaultPath;
        if (!File.Exists(path))
            return new Probe(Kind.UserDict, Status.Ok, "User dictionary", "Created on first save");
        int count = UserDict.Load(path).Count;
        return new Probe(Kind.UserDict, Status.Ok, "User dictionary", $"{count} entries · {path}");
    }
}

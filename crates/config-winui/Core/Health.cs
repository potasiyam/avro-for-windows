using Microsoft.Win32;

namespace AvroKeyboardConfig.Core;

/// Mirror of crates/config/src/health.rs for the install-layer probes.
/// The runtime rows (host, active service, legacy engine, other locale) live
/// in TroubleshootChecks, which builds on these probes; the Home page shows only
/// the summary hero.
public static class Health
{
    public enum Status { Ok, Warn, Fail, Unknown }
    public enum Kind { Registration, InputList, Dictionary, UserDict }

    /// Registry hive a CLSID registration was found in.
    public enum Hive { Machine, User }

    /// A valid registration: the DLL path plus which hive holds it.
    public sealed record Registration(string Path, Hive Hive);

    public sealed record Probe(Kind Kind, Status Status, string Title, string Detail);

    public const string TipClsid = "{48E0917F-240B-4786-B6DF-9C20736E73E8}";
    public const string TipProfile = "{9A808248-44DC-43D6-B384-0005C5626714}";

    /// The registered TIP DLL + hive, or null when no hive holds a CLSID
    /// InprocServer32 entry. HKLM first, HKCU as the fallback (same read order
    /// as crates/config/src/health.rs); HKLM is the install-wide registration,
    /// HKCU is the per-user entry. A valid HKCU entry therefore reads as
    /// registered, so the Home page never offers an elevated repair for one.
    public static Registration? RegisteredDll()
    {
        return Resolve(ReadHive(Registry.LocalMachine), ReadHive(Registry.CurrentUser));
    }

    internal static Registration? Resolve(string? machinePath, string? userPath) =>
        machinePath is not null
            ? new Registration(machinePath, Hive.Machine)
            : userPath is not null
                ? new Registration(userPath, Hive.User)
                : null;

    static string? ReadHive(RegistryKey root)
    {
        using var key = root.OpenSubKey(
            $@"SOFTWARE\Classes\CLSID\{TipClsid}\InprocServer32");
        return (key?.GetValue(null) as string)?.TrimEnd('\0');
    }

    /// The registered TIP DLL path (HKLM first, then HKCU), or null.
    public static string? RegisteredDllPath() => RegisteredDll()?.Path;

    /// The elevated registration command's target: the TIP DLL resolved from
    /// this exe's directory.
    public static string RepairCommand() => $"regsvr32 \"{TipDllPath(AppContext.BaseDirectory)}\"";

    /// The TIP DLL to register, from <paramref name="startDir"/>: beside the exe
    /// in the dev tree, one directory up in the installed layout (the settings
    /// exe lives in INSTALLFOLDER\config, AvroKeyboard.dll in INSTALLFOLDER).
    /// Falls back to the beside-exe path when neither exists, so the command
    /// still names a file. Public: pure FS probe, unit-tested against temp dirs.
    public static string TipDllPath(string startDir)
    {
        var beside = Path.Combine(startDir, "AvroKeyboard.dll");
        if (File.Exists(beside))
            return beside;
        var parent = Directory.GetParent(Path.TrimEndingDirectorySeparator(startDir))?.FullName;
        if (parent is not null)
        {
            var up = Path.Combine(parent, "AvroKeyboard.dll");
            if (File.Exists(up))
                return up;
        }
        return beside;
    }

    public static List<Probe> RunAll(string localeTag)
    {
        return new List<Probe>
        {
            ProbeRegistration(),
            ProbeInputList(localeTag),
            ProbeDictionary(),
            ProbeUserDict(),
        };
    }

    internal static Probe ProbeRegistration(Registration? reg)
    {
        if (reg is null)
            return new Probe(Kind.Registration, Status.Fail, "Registration",
                Strings.S("health_reg_none"));
        var hive = Strings.S(reg.Hive == Hive.Machine
            ? "health_reg_hive_machine"
            : "health_reg_hive_user");
        return File.Exists(reg.Path)
            ? new Probe(Kind.Registration, Status.Ok, "Registration",
                string.Format(Strings.S("health_reg_ok_fmt"), hive, reg.Path))
            : new Probe(Kind.Registration, Status.Fail, "Registration",
                string.Format(Strings.S("health_reg_missing_fmt"), hive, reg.Path));
    }

    static Probe ProbeRegistration() => ProbeRegistration(RegisteredDll());

    /// The profile-key langid half: bn-IN entries live under 0445, bn-BD
    /// under 0845 (input_list.rs convention). Internal: pure, unit-tested.
    internal static string LangidHexFor(string localeTag) =>
        localeTag == "bn-IN" ? "0445" : "0845";

    /// The per-user language-list DWORD is the real "selectable" signal
    /// (input_list.rs::tip_enabled_for_user); the CTF\TIP enable key can lie.
    static Probe ProbeInputList(string localeTag)
    {
        // One builder for the TIP value name - TipInterop.BanglaTipString is
        // the single C# source (Rust twin: input_list.rs::bangla_tip_string);
        // drift here would mean the detector and the installer disagree.
        string valueName = TipInterop.BanglaTipString(localeTag);
        using var key = Registry.CurrentUser.OpenSubKey(
            $@"Control Panel\International\User Profile\{localeTag}");
        var enabled = key?.GetValue(valueName) is int v && v == 1;
        return new Probe(Kind.InputList,
            enabled ? Status.Ok : Status.Fail,
            "Input list",
            enabled ? "Enabled for this user" : valueName);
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
        // A locked/denied user.dict reads as a failed probe, never an
        // exception out of the Home page constructor.
        if (!UserDict.TryLoad(out var dict, path))
            return new Probe(
                Kind.UserDict,
                Status.Fail,
                "User dictionary",
                string.Format(Strings.S("health_user_dict_unreadable_fmt"), path));
        return new Probe(Kind.UserDict, Status.Ok, "User dictionary", $"{dict.Count} entries · {path}");
    }
}

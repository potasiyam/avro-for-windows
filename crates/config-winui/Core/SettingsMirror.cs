using System.Globalization;
using System.Security.AccessControl;
using System.Security.Principal;
using System.Text;
using Microsoft.Win32;

namespace AvroKeyboardConfig.Core;

/// AppContainer-readable mirror of the settings hive (#173). UWP hosts run the
/// TIP inside an AppContainer that cannot read HKCU, so after every save the
/// settings app also publishes the hive as a flat `Name=Value` file under
/// %ProgramData%\Avro Keyboard\users\<SID>\settings.mirror, with read access
/// granted to both package SIDs (ALL APPLICATION PACKAGES and ALL RESTRICTED
/// APPLICATION PACKAGES - LPAC ignores the former). The DLL's reader
/// (crates/tsf/src/settings.rs, `mirror`) parses the same dialect: `#` comments
/// and blank lines skipped, everything after the FIRST `=` is the value.
internal static class SettingsMirror
{
    /// Directory under ProgramData; the file inside is `settings.mirror`.
    internal const string FolderName = "Avro Keyboard";
    internal const string FileName = "settings.mirror";

    /// ALL APPLICATION PACKAGES (S-1-15-2-1) and ALL RESTRICTED APPLICATION
    /// PACKAGES (S-1-15-2-2). Read-only grants - write stays with the user,
    /// Administrators and SYSTEM.
    internal static readonly string[] PackageSids = ["S-1-15-2-1", "S-1-15-2-2"];

    internal static string? MirrorPath() =>
        MirrorPath(Environment.GetFolderPath(Environment.SpecialFolder.CommonApplicationData));

    /// Pure path shape (testable): null when there is no SID or base dir.
    internal static string? MirrorPath(string programData) =>
        string.IsNullOrEmpty(programData) || CurrentSid() is not { Length: > 0 } sid
            ? null
            : Path.Combine(programData, FolderName, "users", sid, FileName);

    internal static string? CurrentSid() => WindowsIdentity.GetCurrent().User?.Value;

    /// Refresh the mirror from the live hive. Best-effort by design: a mirror
    /// failure must never break a settings save, so every error is swallowed.
    internal static void Sync()
    {
        try
        {
            using var key = Registry.CurrentUser.OpenSubKey(Persist.AppKey);
            if (key is null) return;
            var path = MirrorPath();
            if (path is null) return;
            var values = new SortedDictionary<string, string>(StringComparer.Ordinal);
            foreach (var name in key.GetValueNames())
            {
                if (name.Length == 0) continue;
                if (ValueText(key.GetValue(name)) is { } text) values[name] = text;
            }
            var dir = Path.GetDirectoryName(path)!;
            PrepareDirectory(dir);
            var tmp = path + ".tmp";
            File.WriteAllText(tmp, Format(values), new UTF8Encoding(false));
            File.Move(tmp, path, overwrite: true); // same-volume rename: atomic
        }
        catch
        {
            // best-effort: never surface a mirror failure to the user
        }
    }

    /// Registry value as mirror text: strings verbatim, DWORD as decimal,
    /// multi-strings comma-joined (the dialect the DLL parses back).
    internal static string? ValueText(object? value) => value switch
    {
        string s => s,
        int i => i.ToString(CultureInfo.InvariantCulture),
        long l => l.ToString(CultureInfo.InvariantCulture),
        string[] parts => string.Join(",", parts),
        _ => null,
    };

    /// One `Name=Value` line per value, sorted by the caller's dictionary for
    /// a stable file. Line breaks inside a value are flattened to spaces so
    /// one value can never forge another line.
    internal static string Format(IEnumerable<KeyValuePair<string, string>> values)
    {
        var sb = new StringBuilder();
        sb.AppendLine("# Avro Keyboard settings mirror - written by the settings app, read by the TIP. Do not edit.");
        foreach (var (name, value) in values)
        {
            sb.Append(name.Trim())
                .Append('=')
                .AppendLine(value.ReplaceLineEndings(" ").Trim());
        }
        return sb.ToString();
    }

    /// Create the directory if needed and grant inherited read+execute to both
    /// package SIDs, leaving every other ACE untouched.
    internal static void PrepareDirectory(string dir)
    {
        Directory.CreateDirectory(dir);
        var info = new DirectoryInfo(dir);
        var security = info.GetAccessControl();
        var existing = security.GetAccessRules(true, true, typeof(SecurityIdentifier))
            .Cast<FileSystemAccessRule>()
            .Where(r => r.AccessControlType == AccessControlType.Allow)
            .Select(r => r.IdentityReference)
            .ToHashSet();
        var inherit = InheritanceFlags.ContainerInherit | InheritanceFlags.ObjectInherit;
        var changed = false;
        foreach (var sidText in PackageSids)
        {
            var sid = new SecurityIdentifier(sidText);
            if (existing.Contains(sid)) continue;
            security.AddAccessRule(new FileSystemAccessRule(
                sid, FileSystemRights.ReadAndExecute, inherit, PropagationFlags.None, AccessControlType.Allow));
            changed = true;
        }
        if (changed) info.SetAccessControl(security);
    }
}

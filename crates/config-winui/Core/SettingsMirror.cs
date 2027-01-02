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
            if (!PrepareDirectory(dir)) return;
            if (HasReparsePoint(path)) return;
            // Same ownership rule for an existing mirror file: an attacker-
            // owned file keeps implicit WRITE_DAC over whatever we publish
            // over it, so refuse instead of renaming into it.
            if (File.Exists(path) && !OwnedByCurrentUser(new FileInfo(path))) return;
            // Random temp name + CreateNew: an attacker can neither predict
            // the name nor pre-create a file the write would follow, and the
            // rename over the target stays atomic (same volume).
            var tmp = Path.Combine(dir, Path.GetRandomFileName());
            try
            {
                using (var stream = new FileStream(tmp, FileMode.CreateNew, FileAccess.Write, FileShare.None))
                {
                    var bytes = new UTF8Encoding(false).GetBytes(Format(values));
                    stream.Write(bytes, 0, bytes.Length);
                    stream.Flush(flushToDisk: true);
                }
                PrepareFile(tmp);
                File.Move(tmp, path, overwrite: true); // same-volume rename: atomic
            }
            catch
            {
                try { File.Delete(tmp); } catch { }
                throw;
            }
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

    /// Create the directory if needed and give it a PROTECTED explicit DACL:
    /// inherited ACEs (ProgramData grants Everyone modify) are dropped, the
    /// current user, Administrators and SYSTEM keep full control, and both
    /// package SIDs get read+execute inherited by the mirror file. Returns
    /// false - and writes nothing - when a path component is a reparse point,
    /// the leaf is owned by another principal, or the DACL cannot be set.
    internal static bool PrepareDirectory(string dir) => PrepareDirectory(dir, OwnedByCurrentUser);

    /// Owner-check seam: the guard must be assertable on a machine where
    /// setting a foreign owner is refused.
    internal static bool PrepareDirectory(string dir, Func<FileSystemInfo, bool> ownedByCurrentUser)
    {
        try
        {
            if (HasReparsePoint(dir)) return false;
            Directory.CreateDirectory(dir);
            var info = new DirectoryInfo(dir);
            // Ownership guard: ProgramData's parent ACL grants Everyone
            // modify, so another local user can pre-create (or replace) the
            // leaf, and an attacker-owned leaf grants its owner implicit
            // WRITE_DAC that no DACL we set can take back. Refuse to write
            // there (taking ownership back would fight the owner forever).
            // Residual: the parent 'C:/ProgramData/Avro Keyboard' ACL is
            // created by the installer (admin); tightening it is a separate
            // installer follow-up - this code does not touch parent ACLs.
            if (!ownedByCurrentUser(info)) return false;
            var security = info.GetAccessControl();
            ApplyExplicitAcl(security, InheritanceFlags.ContainerInherit | InheritanceFlags.ObjectInherit);
            info.SetAccessControl(security);
            return true;
        }
        catch
        {
            return false;
        }
    }

    /// True when the current process user owns <paramref name="info"/> (a SID
    /// compare, never a name compare). Unreadable ownership fails CLOSED.
    internal static bool OwnedByCurrentUser(FileSystemInfo info)
    {
        try
        {
            FileSystemSecurity? security = info switch
            {
                DirectoryInfo d => d.GetAccessControl(),
                FileInfo f => f.GetAccessControl(),
                _ => null,
            };
            return OwnerIsCurrentUser(
                security?.GetOwner(typeof(SecurityIdentifier)) as SecurityIdentifier);
        }
        catch
        {
            return false;
        }
    }

    /// Pure owner decision (unit-tested): only the current user's own SID
    /// passes; null (no owner) and every other principal are refused.
    internal static bool OwnerIsCurrentUser(SecurityIdentifier? owner)
    {
        var current = WindowsIdentity.GetCurrent().User;
        return owner is not null && current is not null && owner.Equals(current);
    }

    /// The mirror FILE gets the same explicit DACL (no inheritance flags -
    /// it has nothing to inherit to). Applied to the temp file before the
    /// rename, so the published file is never briefly under a weaker DACL.
    static void PrepareFile(string path)
    {
        var info = new FileInfo(path);
        var security = info.GetAccessControl();
        ApplyExplicitAcl(security, InheritanceFlags.None);
        info.SetAccessControl(security);
    }

    /// Drop inheritance and every existing ACE, then add the one explicit
    /// set: current user + Administrators + SYSTEM full control, package
    /// SIDs read+execute.
    static void ApplyExplicitAcl(FileSystemSecurity security, InheritanceFlags inherit)
    {
        security.SetAccessRuleProtection(isProtected: true, preserveInheritance: false);
        foreach (FileSystemAccessRule rule in security.GetAccessRules(true, false, typeof(SecurityIdentifier)))
            security.RemoveAccessRule(rule);
        void Allow(SecurityIdentifier sid, FileSystemRights rights) =>
            security.AddAccessRule(new FileSystemAccessRule(
                sid, rights, inherit, PropagationFlags.None, AccessControlType.Allow));
        Allow(WindowsIdentity.GetCurrent().User!, FileSystemRights.FullControl);
        Allow(new SecurityIdentifier(WellKnownSidType.BuiltinAdministratorsSid, null), FileSystemRights.FullControl);
        Allow(new SecurityIdentifier(WellKnownSidType.LocalSystemSid, null), FileSystemRights.FullControl);
        foreach (var sidText in PackageSids)
            Allow(new SecurityIdentifier(sidText), FileSystemRights.ReadAndExecute);
    }

    /// True when `path` or any EXISTING parent component is a reparse point
    /// (junction/symlink): the trusted mirror must never be written through
    /// one. Walks from the leaf up; not-yet-created components are skipped.
    internal static bool HasReparsePoint(string path)
    {
        for (var current = path; !string.IsNullOrEmpty(current); current = Path.GetDirectoryName(current))
        {
            try
            {
                if ((File.GetAttributes(current) & FileAttributes.ReparsePoint) != 0) return true;
            }
            catch (IOException)
            {
                // component does not exist (yet)
            }
        }
        return false;
    }
}

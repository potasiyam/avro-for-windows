using System.IO;
using System.Runtime.InteropServices;
using System.Threading;
using Microsoft.Win32;

namespace AvroKeyboardConfig.Core;

/// The running host's full build version, read from the shared registry key
/// the tray host publishes status into (Rust twin:
/// crates/config/src/host_status.rs). The About page otherwise shows the
/// host PE FileVersion string (full SemVer; suffix only for legacy
/// base-only PE).
public static class HostStatus
{
    /// REG_SZ under Persist.AppKey; the host writes its full version
    /// (e.g. 0.0.1-alpha.5) on startup and on every status re-publish.
    public const string KeyHostVersion = "HostVersion";

    /// REG_SZ under Persist.AppKey: the host's registration outcome for the
    /// mode-switch combo, stamped with the settings version it applied to
    /// ("{vk}|{mods}|{ok}|{version}", decimal). Rust twin:
    /// crates/config/src/host_status.rs.
    public const string KeyModeSwitchHotkeyStatus = "ModeSwitchHotkeyStatus";

    public enum HotkeyRegVerdict { Pending, Confirmed, Failed, Unknown }

    public readonly record struct ParsedHotkeyStatus(uint Vk, uint Mods, bool Ok, uint Version);

    public static bool TryParseHotkeyStatus(string? published, out ParsedHotkeyStatus status)
    {
        status = default;
        if (string.IsNullOrEmpty(published)) return false;
        var parts = published.Split('|');
        if (parts.Length != 4) return false;
        if (!uint.TryParse(parts[0], System.Globalization.NumberStyles.None, System.Globalization.CultureInfo.InvariantCulture, out uint vk)) return false;
        if (!uint.TryParse(parts[1], System.Globalization.NumberStyles.None, System.Globalization.CultureInfo.InvariantCulture, out uint mods)) return false;
        bool ok;
        if (parts[2] == "0") ok = false;
        else if (parts[2] == "1") ok = true;
        else return false;
        if (!uint.TryParse(parts[3], System.Globalization.NumberStyles.None, System.Globalization.CultureInfo.InvariantCulture, out uint version)) return false;
        status = new ParsedHotkeyStatus(vk, mods, ok, version);
        return true;
    }

    /// Pure verdict for one just-saved combo (issue #115): Failed only on an
    /// exact (vk, mods, version) match with ok=0; Unknown when no host runs
    /// (a stale status must never warn); Pending while the host has not yet
    /// published for this save.
    public static HotkeyRegVerdict HotkeyRegistrationVerdict(
        string? published, uint vk, uint mods, uint settingsVersion, bool hostRunning)
    {
        if (!hostRunning) return HotkeyRegVerdict.Unknown;
        if (!TryParseHotkeyStatus(published, out var s)) return HotkeyRegVerdict.Pending;
        if (s.Vk != vk || s.Mods != mods || s.Version != settingsVersion)
            return HotkeyRegVerdict.Pending;
        return s.Ok ? HotkeyRegVerdict.Confirmed : HotkeyRegVerdict.Failed;
    }

    /// The host's published hotkey status, or null when absent/unreadable.
    public static string? PublishedHotkeyStatus()
    {
        try
        {
            using var key = Registry.CurrentUser.OpenSubKey(Persist.AppKey);
            return key?.GetValue(KeyModeSwitchHotkeyStatus) as string;
        }
        catch (Exception e) when (e is System.Security.SecurityException or UnauthorizedAccessException)
        {
            return null;
        }
    }

    /// The mutex the host holds for its whole lifetime (Rust:
    /// crates/config/src/single.rs::MUTEX_NAME). A published version is
    /// trusted only while this exists, so a host killed without Exit cannot
    /// leave a stale version on screen.
    public const string HostMutexName = @"Local\AvroKeyboardConfig.SingleInstance";

    const uint Synchronize = 0x00100000;

    [DllImport("kernel32.dll", SetLastError = true, ExactSpelling = true, CharSet = CharSet.Unicode)]
    static extern IntPtr OpenMutexW(uint desiredAccess, bool inheritHandle, string name);

    [DllImport("kernel32.dll", SetLastError = true, ExactSpelling = true)]
    static extern bool CloseHandle(IntPtr handle);

    /// Pure display rule: the published full version while the host runs,
    /// otherwise shows host PE FileVersion string (full SemVer; suffix only
    /// for legacy base-only PE). The " (base)" suffix is only honest when
    /// the base actually parses as a version - a missing install reads "not
    /// installed", never "not installed (base)". Unit-tested.
    public static string HostVersionText(
        string? published, string baseVersion, bool hostRunning, string baseSuffix) =>
        hostRunning && !string.IsNullOrWhiteSpace(published)
            ? published!
            : Version.TryParse(baseVersion, out _)
                ? baseVersion + baseSuffix
                : baseVersion;

    /// The host's published full version, or null when absent/unreadable.
    public static string? PublishedHostVersion()
    {
        try
        {
            using var key = Registry.CurrentUser.OpenSubKey(Persist.AppKey);
            return key?.GetValue(KeyHostVersion) as string;
        }
        catch (Exception e) when (e is System.Security.SecurityException or UnauthorizedAccessException)
        {
            return null;
        }
    }

    /// Is the tray host alive (holding its single-instance mutex)? `name` is
    /// injectable so tests can hold a test-named mutex as the trust signal
    /// instead of depending on a real host.
    ///
    /// Opens with SYNCHRONIZE only: a lower-integrity settings app may lack
    /// MUTEX_MODIFY_STATE against an elevated host, and demanding more than
    /// the liveness probe needs would wrongly report the host as stopped.
    public static bool HostRunning(string name = HostMutexName)
    {
        try
        {
            IntPtr handle = OpenMutexW(Synchronize, false, name);
            if (handle == IntPtr.Zero) return false;
            try
            {
                return true;
            }
            finally
            {
                CloseHandle(handle);
            }
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or WaitHandleCannotBeOpenedException)
        {
            return false;
        }
    }
}

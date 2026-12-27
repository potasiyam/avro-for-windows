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

using System.Threading;
using Microsoft.Win32;

namespace AvroKeyboardConfig.Core;

/// The running host's full build version, read from the shared registry key
/// the tray host publishes status into (Rust twin:
/// crates/config/src/host_status.rs). The About page otherwise shows the
/// host PE's X.Y.Z base, which deliberately omits the pre-release label.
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

    /// Pure display rule: the published full version while the host runs,
    /// else the PE base plus the localized "(base)" suffix. Unit-tested.
    public static string HostVersionText(
        string? published, string baseVersion, bool hostRunning, string baseSuffix) =>
        hostRunning && !string.IsNullOrWhiteSpace(published)
            ? published!
            : baseVersion + baseSuffix;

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

    /// Is the tray host alive (holding its single-instance mutex)?
    public static bool HostRunning()
    {
        try
        {
            using var mutex = Mutex.OpenExisting(HostMutexName);
            return true;
        }
        catch (WaitHandleCannotBeOpenedException)
        {
            return false;
        }
        catch (UnauthorizedAccessException)
        {
            return false;
        }
    }
}

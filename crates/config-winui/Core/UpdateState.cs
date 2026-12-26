using System.Globalization;
using System.Runtime.InteropServices;
using Microsoft.Win32;

namespace AvroKeyboardConfig.Core;

/// State shared with the Rust tray host (issue #135). The host owns the
/// WinHttp check and writes LastUpdateCheck / UpdateFailures; this page only
/// reads the last-check time and posts a check request to the host's published
/// hidden window (the same contract as the TIP badge wakes).
public static class UpdateState
{
    public const string KeyCheckUpdatesEnabled = "CheckUpdatesEnabled";
    public const string KeyLastUpdateCheck = "LastUpdateCheck";
    public const string KeyBadgeHwnd = "BadgeHwnd";

    /// Mirrors crates/config/src/badge.rs::WM_APP_UPDATE_CHECK (WM_APP + 3).
    public const uint WmAppUpdateCheck = 0x8000 + 3;

    [DllImport("user32.dll", EntryPoint = "PostMessageW", SetLastError = true)]
    static extern bool PostMessage(IntPtr hWnd, uint msg, IntPtr wParam, IntPtr lParam);

    /// Pure decode of the persisted DWORD, mirrored by the Rust
    /// persist.rs::update_check_enabled twin: 0 = OFF, any other value
    /// (including an absent value) = ON.
    public static bool EnabledFromValue(object? value) =>
        value is not int dword || dword != 0;

    /// Pure inverse of EnabledFromValue, used by the About toggle.
    public static int EnabledToDword(bool enabled) => enabled ? 1 : 0;

    /// Automatic checks default ON when the value is absent (Rust persist.rs).
    public static bool CheckUpdatesEnabled()
    {
        using var key = Registry.CurrentUser.OpenSubKey(Persist.AppKey);
        return EnabledFromValue(key?.GetValue(KeyCheckUpdatesEnabled));
    }

    /// Persist the About page toggle as REG_DWORD under the shared app key.
    public static bool SetCheckUpdatesEnabled(bool enabled)
    {
        using var key = Registry.CurrentUser.CreateSubKey(Persist.AppKey);
        if (key is null) return false;
        key.SetValue(KeyCheckUpdatesEnabled, EnabledToDword(enabled), RegistryValueKind.DWord);
        return true;
    }

    /// REG_DWORD Unix seconds, or null when no check has completed yet.
    public static long? LastCheckUnix()
    {
        using var key = Registry.CurrentUser.OpenSubKey(Persist.AppKey);
        return key?.GetValue(KeyLastUpdateCheck) as int?;
    }

    /// Plain-text display for the About card. No locale data leaves the app.
    public static string LastCheckText()
    {
        long? unix = LastCheckUnix();
        return unix is null ? "Never" : LastCheckText(unix.Value);
    }

    /// Invariant ISO rendering (yyyy-MM-dd HH:mm, local wall time): every
    /// locale reads 2026-12-20 the same way — "12/20" vs "20/12" ambiguity
    /// dies with the locale-dependent "g" format (issue #108).
    public static string LastCheckText(long unix)
    {
        if (unix <= 0) return "Never";
        try
        {
            return DateTimeOffset.FromUnixTimeSeconds(unix).LocalDateTime
                .ToString("yyyy-MM-dd HH:mm", CultureInfo.InvariantCulture);
        }
        catch (ArgumentOutOfRangeException)
        {
            return "Never";
        }
    }

    /// Ask a running host to check now. False = no host HWND published or the
    /// post failed (host gone / UIPI blocked) — the caller shows a toast.
    public static bool RequestCheck()
    {
        using var key = Registry.CurrentUser.OpenSubKey(Persist.AppKey);
        if (key?.GetValue(KeyBadgeHwnd) is not long hwnd || hwnd == 0) return false;
        return PostMessage(new IntPtr(hwnd), WmAppUpdateCheck, IntPtr.Zero, IntPtr.Zero);
    }
}

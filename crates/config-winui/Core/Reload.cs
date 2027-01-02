using System.Runtime.InteropServices;
using Microsoft.Win32;

namespace AvroKeyboardConfig.Core;

/// 1:1 mirror of crates/config/src/reload.rs — the multi-consumer live-reload
/// signal: a SettingsVersion DWORD every loaded DLL polls per keystroke, plus
/// a named auto-reset event whose ONLY waiter is the always-on host.
public static class Reload
{
    public const string SettingsVersionValue = "SettingsVersion";
    public const string HostSignalEvent = @"Local\AvroKeyboard.Host.SettingsChanged";

    public static uint SettingsVersion()
    {
        using var key = Registry.CurrentUser.OpenSubKey(Persist.AppKey);
        return key?.GetValue(SettingsVersionValue) is int v ? unchecked((uint)v) : 0u;
    }

    /// Announce that settings changed: increment SettingsVersion, wake the host.
    /// Returns the new version.
    public static uint BumpSettingsVersion()
    {
        uint next;
        using (var key = Registry.CurrentUser.CreateSubKey(Persist.AppKey))
        {
            if (key is null) return SettingsVersion();
            next = unchecked(SettingsVersion() + 1);
            key.SetValue(SettingsVersionValue, next, RegistryValueKind.DWord);
        }
        // #173: sync AFTER the bump so the AppContainer-readable mirror carries
        // the version that produced it. The pre-bump Sync() calls in Persist
        // stay harmless (this one overwrites with the newer version).
        SettingsMirror.Sync();
        SignalHost();
        return next;
    }

    /// Producer side: create → set → close (safe when no host is running).
    public static bool SignalHost()
    {
        IntPtr h = CreateEventW(IntPtr.Zero, false, false, HostSignalEvent);
        if (h == IntPtr.Zero) return false;
        bool ok = SetEvent(h);
        CloseHandle(h);
        return ok;
    }

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern IntPtr CreateEventW(
        IntPtr lpEventAttributes, [MarshalAs(UnmanagedType.Bool)] bool manualReset,
        [MarshalAs(UnmanagedType.Bool)] bool initialState, string lpName);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    static extern bool SetEvent(IntPtr hEvent);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    static extern bool CloseHandle(IntPtr hObject);
}

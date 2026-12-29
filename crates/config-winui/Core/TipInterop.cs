using System.Runtime.InteropServices;

namespace AvroKeyboardConfig.Core;

/// input.dll!InstallLayoutOrTip — the same "add a keyboard" primitive the
/// Settings app uses (undocumented export; a missing one throws, handled
/// here). Mirror of input_list.rs::ensure_tip_enabled.
public static class TipInterop
{
    public const string TipClsid = "{48E0917F-240B-4786-B6DF-9C20736E73E8}";
    public const string TipProfile = "{9A808248-44DC-43D6-B384-0005C5626714}";

    public static string BanglaTipString(string localeTag) =>
        $"{(localeTag == "bn-IN" ? "0445" : "0845")}:{TipClsid}{TipProfile}";

    [DllImport("input.dll", EntryPoint = "InstallLayoutOrTip", CharSet = CharSet.Unicode, SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool InstallLayoutOrTip(string? layoutOrTip, uint dwFlags);

    /// Self-heal "Input list" (mirror of input_list.rs::ensure_tip_enabled):
    /// add the TIP under the bn-BD/bn-IN language entry. Best-effort, two
    /// attempts: ILOT can race ctfmon's cache right after logon or an
    /// uninstall/reinstall, and one silent miss must not leave the user
    /// without a keyboard until the next manual visit to Settings.
    public static bool EnsureTipEnabled(string localeTag)
    {
        for (int attempt = 0; attempt < 2; attempt++)
        {
            try
            {
                if (InstallLayoutOrTip(BanglaTipString(localeTag), 0))
                {
                    return true;
                }
            }
            catch (Exception)
            {
                // missing export: no point retrying
                return false;
            }
        }
        return false;
    }
}

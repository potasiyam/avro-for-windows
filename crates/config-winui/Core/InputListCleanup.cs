using Microsoft.Win32;

namespace AvroKeyboardConfig.Core;

/// The registry half of the Rust twin (input_list.rs::disable_tip_for_tag):
/// after TSF EnableLanguageProfile(FALSE) removes the LIVE entry, delete our
/// TIP value under the tag's User Profile key and prune the key plus the
/// Languages entry when it empties. The Troubleshoot DETECTS the problem by reading
/// that value, so the repair must leave the same value gone - otherwise the
/// row keeps warning after a successful TSF call.
public static class InputListCleanup
{
    /// Returns true when a TIP value was removed.
    public static bool RemoveForTag(string tag)
    {
        const string basePath = @"Control Panel\International\User Profile";
        var path = $@"{basePath}\{tag}";
        var valueName = TipInterop.BanglaTipString(tag);
        using (var key = Registry.CurrentUser.OpenSubKey(path, writable: true))
        {
            if (key is null || key.GetValue(valueName) is null)
                return false;
            key.DeleteValue(valueName, throwOnMissingValue: false);
            if (key.ValueCount > 0)
                return true;
        }
        // Ours was the language's only input method: prune the empty key and
        // the language entry, exactly like the Rust twin.
        using (var langsKey = Registry.CurrentUser.OpenSubKey(basePath, writable: true))
        {
            if (langsKey?.GetValue("Languages") is string[] langs)
                langsKey.SetValue("Languages", LanguagesWithout(langs, tag),
                    RegistryValueKind.MultiString);
        }
        Registry.CurrentUser.DeleteSubKeyTree(path, throwOnMissingSubKey: false);
        return true;
    }

    /// The Languages list with the tag removed and the empty entries the
    /// REG_MULTI_SZ terminator produces dropped (the Rust twin's
    /// prune_languages). Pure - pinned by tests.
    public static string[] LanguagesWithout(string[] langs, string tag) =>
        langs.Where(l => !string.IsNullOrEmpty(l) && l != tag).ToArray();
}

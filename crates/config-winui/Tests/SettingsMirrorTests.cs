using System.Security.AccessControl;
using System.Security.Principal;
using AvroKeyboardConfig.Core;
using Xunit;

namespace AvroKeyboardConfig.Core.Tests;

/// #173: the mirror dialect is a wire contract with the DLL reader
/// (crates/tsf/src/settings.rs `mirror::parse`) - `#` comments and blank
/// lines skipped, everything after the FIRST `=` is the value.
public class SettingsMirrorTests
{
    static Dictionary<string, string> ParseLikeTheDll(string text)
    {
        var map = new Dictionary<string, string>();
        foreach (var raw in text.Split('\n'))
        {
            var line = raw.Trim();
            if (line.Length == 0 || line.StartsWith('#')) continue;
            var eq = line.IndexOf('=');
            if (eq < 0) continue;
            map[line[..eq].Trim()] = line[(eq + 1)..].Trim();
        }
        return map;
    }

    [Fact]
    public void Format_round_trips_through_the_dll_parser()
    {
        var text = SettingsMirror.Format(new SortedDictionary<string, string>(StringComparer.Ordinal)
        {
            ["LatinPreedit"] = "YES",
            ["SettingsVersion"] = "42",
            ["TouchModePillHiddenApps"] = "code.exe,notepad.exe",
        });
        var parsed = ParseLikeTheDll(text);
        Assert.Equal(3, parsed.Count);
        Assert.Equal("YES", parsed["LatinPreedit"]);
        Assert.Equal("42", parsed["SettingsVersion"]);
        Assert.Equal("code.exe,notepad.exe", parsed["TouchModePillHiddenApps"]);
        Assert.True(text.StartsWith('#'), "header must be a comment the DLL skips");
    }

    [Fact]
    public void Format_flattens_line_breaks_so_a_value_cannot_forge_a_line()
    {
        var text = SettingsMirror.Format(new[] { KeyValuePair.Create("Evil", "x\r\nInjected=YES") });
        var parsed = ParseLikeTheDll(text);
        Assert.False(parsed.ContainsKey("Injected"), "a line break must not become a second entry");
        Assert.Equal("x Injected=YES", parsed["Evil"]);
    }

    [Fact]
    public void Format_keeps_equals_signs_inside_values()
    {
        var text = SettingsMirror.Format(new[] { KeyValuePair.Create("K", "a=b=c") });
        Assert.Equal("a=b=c", ParseLikeTheDll(text)["K"]);
    }

    [Fact]
    public void ValueText_covers_the_registry_kinds_the_hive_uses()
    {
        Assert.Equal("YES", SettingsMirror.ValueText("YES"));
        Assert.Equal("7", SettingsMirror.ValueText(7));
        Assert.Equal("a,b", SettingsMirror.ValueText(new[] { "a", "b" }));
        Assert.Null(SettingsMirror.ValueText(null));
        Assert.Null(SettingsMirror.ValueText(new object()));
    }

    [Fact]
    public void MirrorPath_is_none_without_a_base_directory()
    {
        Assert.Null(SettingsMirror.MirrorPath(""));
    }

    [Fact]
    public void MirrorPath_nests_under_users_and_the_current_sid()
    {
        var sid = SettingsMirror.CurrentSid();
        Assert.False(string.IsNullOrEmpty(sid));
        var path = SettingsMirror.MirrorPath(@"C:\ProgramData");
        Assert.NotNull(path);
        Assert.EndsWith(Path.Combine("users", sid!, SettingsMirror.FileName), path);
    }

    [Fact]
    public void PrepareDirectory_grants_read_only_to_both_package_sids()
    {
        var dir = Path.Combine(Path.GetTempPath(), "avro_mirror_acl_test_" + Guid.NewGuid().ToString("N"));
        try
        {
            SettingsMirror.PrepareDirectory(dir);
            SettingsMirror.PrepareDirectory(dir); // idempotent: no duplicate ACEs
            var acl = new DirectoryInfo(dir).GetAccessControl();
            var rules = acl.GetAccessRules(true, true, typeof(SecurityIdentifier))
                .Cast<FileSystemAccessRule>()
                .Where(r => r.AccessControlType == AccessControlType.Allow)
                .ToList();
            foreach (var sidText in SettingsMirror.PackageSids)
            {
                var matches = rules.Where(r => r.IdentityReference.Value == sidText).ToList();
                Assert.Single(matches);
                Assert.Equal(FileSystemRights.ReadAndExecute, matches[0].FileSystemRights & FileSystemRights.ReadAndExecute);
                Assert.Equal(0, (int)(matches[0].FileSystemRights & FileSystemRights.Write));
            }
        }
        finally
        {
            if (Directory.Exists(dir)) Directory.Delete(dir, recursive: true);
        }
    }
}

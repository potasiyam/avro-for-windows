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
    public void HasReparsePoint_is_false_for_a_missing_path_and_a_plain_directory()
    {
        var missing = Path.Combine(Path.GetTempPath(), "avro_mirror_missing_" + Guid.NewGuid().ToString("N"));
        Assert.False(SettingsMirror.HasReparsePoint(missing), "a not-yet-created component is not a reparse point");

        var dir = Path.Combine(Path.GetTempPath(), "avro_mirror_plain_" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(dir);
        try
        {
            Assert.False(SettingsMirror.HasReparsePoint(dir), "a plain directory is not a reparse point");
            Assert.False(SettingsMirror.HasReparsePoint(Path.Combine(dir, SettingsMirror.FileName)),
                "a missing file under a plain directory is not a reparse point");
        }
        finally
        {
            Directory.Delete(dir, recursive: true);
        }
    }

    [Fact]
    public void OwnerIsCurrentUser_accepts_only_the_process_user()
    {
        Assert.True(SettingsMirror.OwnerIsCurrentUser(WindowsIdentity.GetCurrent().User));
        Assert.False(SettingsMirror.OwnerIsCurrentUser(
            new SecurityIdentifier(WellKnownSidType.BuiltinAdministratorsSid, null)));
        Assert.False(SettingsMirror.OwnerIsCurrentUser(null));
    }

    [Fact]
    public void PrepareDirectory_refuses_a_leaf_whose_owner_check_fails()
    {
        // Deterministic everywhere: the owner check is injected, so the
        // refusal path runs even where a foreign owner cannot be set.
        var dir = Path.Combine(Path.GetTempPath(), "avro_mirror_seam_" + Guid.NewGuid().ToString("N"));
        try
        {
            Assert.False(SettingsMirror.PrepareDirectory(dir, _ => false),
                "a leaf whose owner check fails must be refused");
            Assert.True(SettingsMirror.PrepareDirectory(dir, SettingsMirror.OwnedByCurrentUser),
                "the same dir with the real owner check must be prepared");
        }
        finally
        {
            if (Directory.Exists(dir)) Directory.Delete(dir, recursive: true);
        }
    }

    [Fact]
    public void PrepareDirectory_refuses_a_leaf_owned_by_another_principal()
    {
        // The leaf under ProgramData can be pre-created by another local user;
        // its owner keeps implicit WRITE_DAC, so the mirror must refuse it
        // rather than write inside it.
        var dir = Path.Combine(Path.GetTempPath(), "avro_mirror_owner_" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(dir);
        var info = new DirectoryInfo(dir);
        var original = info.GetAccessControl().GetOwner(typeof(SecurityIdentifier)) as SecurityIdentifier;
        try
        {
            var acl = info.GetAccessControl();
            var foreignOwnerSet = true;
            try
            {
                acl.SetOwner(new SecurityIdentifier(WellKnownSidType.BuiltinUsersSid, null));
                info.SetAccessControl(acl);
            }
            catch (Exception e) when (e is UnauthorizedAccessException or PrivilegeNotHeldException or IOException
                or InvalidOperationException)
            {
                // The machine refuses the owner change (measured on a
                // non-elevated desktop: SetAccessControl throws
                // InvalidOperationException "The security identifier is not
                // allowed to be the owner of this object", HResult
                // 0x80131509 with no inner exception - so the filter cannot
                // narrow on a native error code). The OWNER RE-CHECK below,
                // not the exception type, is the discriminator: any of the
                // caught types is swallowed only when the owner provably did
                // not change - the filter is intentionally broad because the
                // machine can refuse the owner change with several types.
                // Anything else is a real failure.
                foreignOwnerSet = false;
                Assert.True(
                    Equals(info.GetAccessControl().GetOwner(typeof(SecurityIdentifier)), original),
                    $"a refused owner change must leave the owner unchanged ({e.GetType().Name}: {e.Message})");
            }
            if (foreignOwnerSet)
            {
                Assert.False(SettingsMirror.PrepareDirectory(dir),
                    "a leaf owned by another principal must be refused, not re-ACLed");
            }
            else
            {
                // The owner change was refused, so the leaf is still ours and
                // preparation must succeed - the refusal above is about a
                // foreign owner, not about this directory.
                Assert.True(SettingsMirror.PrepareDirectory(dir));
            }
        }
        finally
        {
            try
            {
                var acl = info.GetAccessControl();
                if (original is not null)
                {
                    acl.SetOwner(original);
                    info.SetAccessControl(acl);
                }
            }
            catch { }
            try { Directory.Delete(dir, recursive: true); } catch { }
        }
    }

    [Fact]
    public void PrepareDirectory_sets_a_protected_dacl_with_read_only_package_access()
    {
        var dir = Path.Combine(Path.GetTempPath(), "avro_mirror_acl_test_" + Guid.NewGuid().ToString("N"));
        try
        {
            Assert.True(SettingsMirror.PrepareDirectory(dir));
            Assert.True(SettingsMirror.PrepareDirectory(dir)); // idempotent: no duplicate ACEs
            var acl = new DirectoryInfo(dir).GetAccessControl();
            Assert.True(acl.AreAccessRulesProtected, "inherited ACEs (ProgramData Everyone) must be dropped");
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
            foreach (var sid in new[]
            {
                WindowsIdentity.GetCurrent().User!,
                new SecurityIdentifier(WellKnownSidType.BuiltinAdministratorsSid, null),
                new SecurityIdentifier(WellKnownSidType.LocalSystemSid, null),
            })
            {
                var matches = rules.Where(r => r.IdentityReference.Equals(sid)).ToList();
                Assert.Single(matches);
                Assert.Equal(FileSystemRights.FullControl, matches[0].FileSystemRights);
            }
        }
        finally
        {
            if (Directory.Exists(dir)) Directory.Delete(dir, recursive: true);
        }
    }
}

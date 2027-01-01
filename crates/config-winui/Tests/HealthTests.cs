using AvroKeyboardConfig.Core;
using Xunit;

namespace AvroKeyboardConfig.Core.Tests;

/// Read-order resolution: HKLM wins, HKCU is the fallback. A HKCU-only
/// registration still reads as registered (the old code reported "not
/// registered" and offered an elevated repair), and the hive is reported so
/// the detail text can name it.
///
/// Shares the "Strings language" collection with CatalogTests: both swap the
/// process-global `Strings.SetLang`, and xunit runs classes in parallel by
/// default (a concurrent swap made CatalogTests.Set_lang_swaps flake).
[Collection("Strings language")]
public class HealthRegistrationTests
{
    [Fact]
    public void Hkcu_only_registration_resolves_to_the_user_hive()
    {
        var reg = Health.Resolve(null, @"C:\Users\u\Avro\AvroKeyboard.dll");
        Assert.NotNull(reg);
        Assert.Equal(Health.Hive.User, reg!.Hive);
        Assert.Equal(@"C:\Users\u\Avro\AvroKeyboard.dll", reg.Path);
    }

    [Fact]
    public void Hklm_wins_when_both_hives_hold_a_registration()
    {
        var reg = Health.Resolve(
            @"C:\Program Files\Avro\AvroKeyboard.dll",
            @"C:\Users\u\AppData\Local\Avro\AvroKeyboard.dll");
        Assert.NotNull(reg);
        Assert.Equal(Health.Hive.Machine, reg!.Hive);
    }

    [Fact]
    public void Neither_hive_returns_null()
    {
        Assert.Null(Health.Resolve(null, null));
    }

    [Fact]
    public void Repair_command_targets_the_dll_beside_the_app()
    {
        // Full-string equality: a prefix/suffix assert passes for any
        // directory, so it would not catch a wrong TipDllPath.
        Assert.Equal($"regsvr32 \"{Health.TipDllPath(AppContext.BaseDirectory)}\"", Health.RepairCommand());
    }

    [Fact]
    public void Valid_per_user_registration_reads_ok()
    {
        // A HKCU-only registration must not surface as "TIP is not
        // registered" nor trigger the elevated repair: it reads Ok.
        var dir = Path.Combine(Path.GetTempPath(), "avro_health_" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(dir);
        var original = Strings.Current;
        try
        {
            File.WriteAllText(Path.Combine(dir, "AvroKeyboard.dll"), "x");
            Strings.SetLang(Lang.En);
            var probe = Health.ProbeRegistration(
                new Health.Registration(Path.Combine(dir, "AvroKeyboard.dll"), Health.Hive.User));

            Assert.Equal(Health.Status.Ok, probe.Status);
            Assert.Contains("per-user HKCU", probe.Detail);
            Assert.Contains("TIP registered", probe.Detail);
        }
        finally
        {
            Strings.SetLang(original);
            Directory.Delete(dir, recursive: true);
        }
    }

    [Fact]
    public void Missing_registration_reports_the_hive_it_looked_for()
    {
        var dir = Path.Combine(Path.GetTempPath(), "avro_health_" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(dir);
        var original = Strings.Current;
        try
        {
            Strings.SetLang(Lang.En);
            var probe = Health.ProbeRegistration(
                new Health.Registration(Path.Combine(dir, "missing.dll"), Health.Hive.Machine));

            Assert.Equal(Health.Status.Fail, probe.Status);
            Assert.Contains("per-machine HKLM", probe.Detail);
            Assert.Contains("Registered DLL is missing", probe.Detail);
        }
        finally
        {
            Strings.SetLang(original);
            Directory.Delete(dir, recursive: true);
        }
    }
}

/// The repair command's target must be a DLL that actually exists in BOTH
/// layouts: beside the settings exe in the dev tree, one directory up in the
/// install (exe in INSTALLFOLDER\config, AvroKeyboard.dll in INSTALLFOLDER).
public class RepairTargetTests
{
    static string TempTree()
    {
        var dir = Path.Combine(Path.GetTempPath(), "avro_repair_" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(dir);
        return dir;
    }

    [Fact]
    public void Beside_the_exe_wins()
    {
        var root = TempTree();
        try
        {
            var config = Path.Combine(root, "config");
            Directory.CreateDirectory(config);
            File.WriteAllText(Path.Combine(config, "AvroKeyboard.dll"), "x");
            File.WriteAllText(Path.Combine(root, "AvroKeyboard.dll"), "x");
            Assert.Equal(Path.Combine(config, "AvroKeyboard.dll"), Health.TipDllPath(config));
        }
        finally { Directory.Delete(root, recursive: true); }
    }

    [Fact]
    public void Installed_layout_resolves_one_directory_up()
    {
        var root = TempTree();
        try
        {
            var config = Path.Combine(root, "config");
            Directory.CreateDirectory(config);
            File.WriteAllText(Path.Combine(root, "AvroKeyboard.dll"), "x");
            Assert.Equal(Path.Combine(root, "AvroKeyboard.dll"), Health.TipDllPath(config));
        }
        finally { Directory.Delete(root, recursive: true); }
    }

    [Fact]
    public void Falls_back_to_the_beside_exe_path_when_neither_exists()
    {
        var root = TempTree();
        try
        {
            var config = Path.Combine(root, "config");
            Directory.CreateDirectory(config);
            Assert.Equal(Path.Combine(config, "AvroKeyboard.dll"), Health.TipDllPath(config));
        }
        finally { Directory.Delete(root, recursive: true); }
    }

    // ---- #177: TSF-first Keyboard list probe -------------------------------

    [Fact]
    public void Input_list_uses_tsf_when_it_answers_even_if_the_registry_key_is_absent()
    {
        var ok = Health.InputListProbe(true, null, "bn-BD");
        Assert.Equal(Health.Status.Ok, ok.Status);
        Assert.Contains("Bangla (Bangladesh) - Avro", ok.Detail);
        Assert.Contains("TSF", ok.Detail);

        var disabled = Health.InputListProbe(false, 1, "bn-IN");
        Assert.Equal(Health.Status.Fail, disabled.Status);
        Assert.Contains("Bangla (India) - Avro", disabled.Detail);
        Assert.Contains("TSF", disabled.Detail);
        // Never a raw registry value name in the detail.
        Assert.DoesNotContain(TipInterop.BanglaTipString("bn-IN"), disabled.Detail);
    }

    [Fact]
    public void Input_list_falls_back_to_the_registry_only_when_tsf_cannot_answer()
    {
        var ok = Health.InputListProbe(null, 1, "bn-BD");
        Assert.Equal(Health.Status.Ok, ok.Status);
        Assert.Contains("registry", ok.Detail);

        var absent = Health.InputListProbe(null, null, "bn-BD");
        Assert.Equal(Health.Status.Unknown, absent.Status);
        Assert.Contains("Bangla (Bangladesh) - Avro", absent.Detail);
        Assert.DoesNotContain(TipInterop.BanglaTipString("bn-BD"), absent.Detail);
        // Unknown offers no Repair verb - only a real Fail does.
        Assert.Null(TroubleshootChecks.ActionFor("input_list", absent.Status));

        // A present-but-disabled registry value is real evidence -> Fail + Repair.
        var off = Health.InputListProbe(null, 0, "bn-BD");
        Assert.Equal(Health.Status.Fail, off.Status);
        Assert.Equal(Strings.S("btn_repair"), TroubleshootChecks.ActionFor("input_list", off.Status));
    }

    [Fact]
    public void Keyboard_name_matches_the_selected_locale()
    {
        Assert.Equal("Bangla (Bangladesh) - Avro", Health.KeyboardName("bn-BD"));
        Assert.Equal("Bangla (India) - Avro", Health.KeyboardName("bn-IN"));
    }
}

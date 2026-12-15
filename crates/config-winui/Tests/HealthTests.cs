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
        Assert.StartsWith("regsvr32 \"", Health.RepairCommand());
        Assert.EndsWith("AvroKeyboard.dll\"", Health.RepairCommand());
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
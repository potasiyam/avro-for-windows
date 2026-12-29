using AvroKeyboardConfig.Core;
using Xunit;

namespace AvroKeyboardConfig.Core.Tests;

/// Pure interop mappings — the constants the switch/TIP paths depend on
/// (each pinned here so a refactor can never silently move them).
public class InteropPureTests
{
    [Theory]
    [InlineData(0x0409, true)]  // en-US
    [InlineData(0x0809, true)]  // en-GB
    [InlineData(0x0C09, true)]  // en-AU
    [InlineData(0x0009, true)]
    [InlineData(0x0411, false)] // ja-JP
    [InlineData(0x0445, false)] // bn-BD
    [InlineData(0x0845, false)] // bn-IN
    public void English_langid_predicate_accepts_the_whole_english_family(ushort langid, bool expected)
    {
        Assert.Equal(expected, SwitchInterop.IsEnglishLangid(langid));
    }

    [Theory]
    [InlineData("bn-IN", 0x0445)]
    [InlineData("bn-BD", 0x0845)]
    [InlineData("garbage", 0x0845)]
    public void Bangla_langid_follows_the_locale_entry(string localeTag, ushort expected)
    {
        Assert.Equal(expected, SwitchInterop.BanglaLangidFor(localeTag));
    }

    [Fact]
    public void Tip_string_uses_the_same_langid_half_as_the_registry_probe()
    {
        Assert.Equal($"0445:{TipInterop.TipClsid}{TipInterop.TipProfile}",
            TipInterop.BanglaTipString("bn-IN"));
        Assert.Equal($"0845:{TipInterop.TipClsid}{TipInterop.TipProfile}",
            TipInterop.BanglaTipString("bn-BD"));
    }

    [Theory]
    [InlineData("bn-IN", "0445")]
    [InlineData("bn-BD", "0845")]
    public void Health_probe_and_tip_string_agree_on_langid_hex(string localeTag, string hex)
    {
        Assert.Equal(hex, Health.LangidHexFor(localeTag));
        Assert.StartsWith(hex, TipInterop.BanglaTipString(localeTag));
    }
}

/// FS walk-up finders (Health.FindDatabase / ParserEngine.FindData) against
/// real temp trees.
public class FindersTests
{
    string MakeTempDir()
    {
        string dir = Path.Combine(Path.GetTempPath(), $"avro_cs_tests_{Guid.NewGuid():N}");
        Directory.CreateDirectory(dir);
        return dir;
    }

    [Fact]
    public void FindDatabase_sees_the_data_subfolder_two_levels_up()
    {
        string root = MakeTempDir();
        try
        {
            string deep = Path.Combine(root, "target", "debug", "deps");
            Directory.CreateDirectory(deep);
            string db = Path.Combine(root, "data", "Database.db3");
            Directory.CreateDirectory(Path.GetDirectoryName(db)!);
            File.WriteAllText(db, "x");

            Assert.Equal(db, Health.FindDatabase(deep));
        }
        finally { Directory.Delete(root, recursive: true); }
    }

    [Fact]
    public void FindDatabase_prefers_the_closest_match()
    {
        string root = MakeTempDir();
        try
        {
            string level1 = Path.Combine(root, "bin");
            Directory.CreateDirectory(level1);
            File.WriteAllText(Path.Combine(root, "Database.db3"), "root");
            File.WriteAllText(Path.Combine(level1, "Database.db3"), "near");

            Assert.Equal(Path.Combine(level1, "Database.db3"), Health.FindDatabase(level1));
        }
        finally { Directory.Delete(root, recursive: true); }
    }

    [Fact]
    public void FindDatabase_returns_null_when_nothing_exists()
    {
        string root = MakeTempDir();
        try
        {
            string deep = Path.Combine(root, "a", "b", "c", "d", "e"); // beyond the 4-parent walk
            Directory.CreateDirectory(deep);
            Assert.Null(Health.FindDatabase(deep));
        }
        finally { Directory.Delete(root, recursive: true); }
    }

    [Fact]
    public void FindData_sees_both_repo_layouts()
    {
        string root = MakeTempDir();
        try
        {
            string ownData = Path.Combine(root, "data");
            Directory.CreateDirectory(ownData);
            File.WriteAllText(Path.Combine(ownData, "autodict.dct"), "x");
            // The payload-repo sibling layout: <dir>\avro-for-windows\data\.
            string siblingData = Path.Combine(root, "avro-for-windows", "data");
            Directory.CreateDirectory(siblingData);
            File.WriteAllText(Path.Combine(siblingData, "Database.db3"), "x");

            Assert.Equal(Path.Combine(ownData, "autodict.dct"),
                ParserEngine.FindData(root, "autodict.dct"));
            Assert.Equal(Path.Combine(siblingData, "Database.db3"),
                ParserEngine.FindData(root, "Database.db3"));
            // A name that exists in NO layout - asserting null on a REAL file
            // name is not hermetic: when the temp dir happens to sit inside a
            // checkout (TEMP redirected under the repo), the upward walk finds
            // the repo's own data\ and the test fails for the wrong reason.
            Assert.Null(ParserEngine.FindData(root, "avro-missing-probe.db3"));
        }
        finally { Directory.Delete(root, recursive: true); }
    }
}

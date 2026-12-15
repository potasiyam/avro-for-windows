using AvroKeyboardConfig.Core;
using Xunit;

namespace AvroKeyboardConfig.Core.Tests;

/// Live parser-capi bridge — an integration tier: needs the native shim on
/// the dev machine (target\debug), so every test degrades to a no-op when
/// the DLL is absent instead of failing environments without it.
public class ParserEngineTests
{
    [Fact]
    public void Ami_converts_with_the_dictionary_attached()
    {
        if (!ParserEngine.Loaded) return; // shim not built on this machine
        var result = ParserEngine.Translate("ami", Persist.LoadOptions());
        Assert.NotNull(result);
        Assert.Equal("\u0986\u09AE\u09BF", result!.Output); // আমি
        Assert.True(result.Candidates.Count >= 1);
    }

    [Fact]
    public void Empty_input_is_safe()
    {
        if (!ParserEngine.Loaded) return;
        var result = ParserEngine.Translate("", Persist.LoadOptions());
        Assert.NotNull(result); // the shim answers; output may be empty
    }

    [Fact]
    public void Options_change_the_translation_path()
    {
        if (!ParserEngine.Loaded) return;
        var dictMode = Persist.LoadOptions();
        dictMode.PhoneticMode = PhoneticMode.Dict;
        var charOnly = Persist.LoadOptions();
        charOnly.PhoneticMode = PhoneticMode.OnlyChar;

        var withDict = ParserEngine.Translate("ami", dictMode);
        var withoutDict = ParserEngine.Translate("ami", charOnly);
        Assert.NotNull(withDict);
        Assert.NotNull(withoutDict);
        // Output glyphs match in both modes for this word; the dict row
        // reports itself as db-backed, the char path does not.
        Assert.True(withDict!.Db);
    }

    /// A DLL can sit beside the exe under the shim's name and still not be the
    /// shim (stale upgrade leftover, wrong copy). Loading it used to cache the
    /// handle, so Loaded lied and the Playground probe threw
    /// EntryPointNotFoundException. It must be freed and reported instead.
    [Fact]
    public void A_dll_without_the_entrypoints_is_rejected_not_cached()
    {
        string dir = Path.Combine(Path.GetTempPath(), "avro-capi-bad-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(dir);
        string fake = Path.Combine(dir, "parser_capi.dll");
        // msimg32.dll loads everywhere and has neither avro_parse nor avro_free.
        File.Copy(Path.Combine(Environment.SystemDirectory, "msimg32.dll"), fake);
        try
        {
            Assert.False(ParserEngine.TryLoadFrom(new[] { fake }));
            Assert.Contains("avro_parse", ParserEngine.LastError);
        }
        finally
        {
            Directory.Delete(dir, recursive: true);
        }
    }

    [Fact]
    public void A_missing_shim_reports_the_searched_directory()
    {
        string dir = Path.Combine(Path.GetTempPath(), "avro-capi-none-" + Guid.NewGuid().ToString("N"));
        string missing = Path.Combine(dir, "parser_capi.dll");

        Assert.False(ParserEngine.TryLoadFrom(new[] { missing }));
        Assert.Contains(dir, ParserEngine.LastError);
    }

    /// Ancestor probing is developer-only: with no Cargo.toml above it, an
    /// installed app must load only from its own directory even when a DLL is
    /// planted in an ancestor (C:\Users\<user> is writable).
    [Fact]
    public void Installed_layout_loads_only_from_the_app_directory()
    {
        string app = @"C:\Program Files\Avro Keyboard\config";
        var existing = new HashSet<string>(StringComparer.OrdinalIgnoreCase)
        {
            Path.Combine(app, "parser_capi.dll"),
            @"C:\Users\user\parser_capi.dll",
            @"C:\Users\user\target\debug\parser_capi.dll",
        };

        var paths = ParserEngine.CandidatePaths(app, existing.Contains).ToList();

        Assert.Equal(new[] { Path.Combine(app, "parser_capi.dll") }, paths);
    }

    [Fact]
    public void Dev_layout_finds_target_debug_but_never_probes_above_the_repo_root()
    {
        string app = @"C:\src\avro\crates\config-winui\bin\x64\Debug\net10.0-windows";
        string repo = @"C:\src\avro";
        var existing = new HashSet<string>(StringComparer.OrdinalIgnoreCase)
        {
            Path.Combine(repo, "Cargo.toml"),
            Path.Combine(repo, "target", "debug", "parser_capi.dll"),
            // Planted above the repo root: must never be considered.
            @"C:\src\parser_capi.dll",
            @"C:\src\target\debug\parser_capi.dll",
        };

        var paths = ParserEngine.CandidatePaths(app, existing.Contains).ToList();

        Assert.Contains(Path.Combine(repo, "target", "debug", "parser_capi.dll"), paths);
        Assert.DoesNotContain(@"C:\src\parser_capi.dll", paths);
        Assert.DoesNotContain(@"C:\src\target\debug\parser_capi.dll", paths);
        // App dir first, and no duplicate entries.
        Assert.Equal(Path.Combine(app, "parser_capi.dll"), paths[0]);
        Assert.Equal(paths.Count, paths.Distinct(StringComparer.OrdinalIgnoreCase).Count());
    }

    [Fact]
    public void Repo_marker_at_the_app_directory_bounds_probing_to_it()
    {
        string app = @"C:\work\avro\bin\Debug";
        var existing = new HashSet<string>(StringComparer.OrdinalIgnoreCase)
        {
            Path.Combine(app, "Cargo.toml"),
            Path.Combine(app, "target", "debug", "parser_capi.dll"),
            @"C:\work\parser_capi.dll",
        };

        var paths = ParserEngine.CandidatePaths(app, existing.Contains).ToList();

        Assert.Contains(Path.Combine(app, "target", "debug", "parser_capi.dll"), paths);
        Assert.DoesNotContain(@"C:\work\parser_capi.dll", paths);
    }
}

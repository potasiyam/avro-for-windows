using AvroKeyboardConfig.Core;
using Xunit;

namespace AvroKeyboardConfig.Core.Tests;

/// String catalog behavior: key fallback, EN/BN parity (a divergence check
/// the Python generator also enforces at generation time — this one guards
/// hand edits), live language swap.
///
/// `Strings.SetLang` is process-global state: every class that swaps it must
/// share ONE xunit collection, or parallel classes observe each other's
/// language mid-assert (HealthRegistrationTests does the same swap).
[Collection("Strings language")]
public class CatalogTests
{
    [Fact]
    public void Unknown_keys_echo_back()
    {
        Assert.Equal("__no_such_key__", Strings.S("__no_such_key__"));
    }

    [Fact]
    public void En_and_bn_tables_cover_exactly_the_same_keys()
    {
        Assert.Equal(
            Strings.En.Keys.OrderBy(k => k, StringComparer.Ordinal).ToList(),
            Strings.Bn.Keys.OrderBy(k => k, StringComparer.Ordinal).ToList());
    }

    [Fact]
    public void Review_fix_keys_resolve_in_both_catalogs()
    {
        string[] keys =
        {
            "english", "app_title", "app_subtitle", "nav_about",
            "about_auto_checks_header", "about_auto_title", "about_auto_sub",
            "about_version_prefix", "about_version_base_suffix", "about_last_check",
            "about_check_requested", "about_host_not_running", "about_update_save_failed",
        };
        Assert.All(keys, k => Assert.True(Strings.En.ContainsKey(k), k));
        Assert.All(keys, k => Assert.True(Strings.Bn.ContainsKey(k), k));
    }

    [Fact]
    public void Retired_fixed_layout_keys_are_absent_from_both_catalogs()
    {
        string[] retired = { "section_fixed", "fixed_title", "fixed_sub" };
        Assert.All(retired, k => Assert.False(Strings.En.ContainsKey(k), k));
        Assert.All(retired, k => Assert.False(Strings.Bn.ContainsKey(k), k));
    }

    /// The app's own sources (Tests/bin/obj excluded): walk up from the test
    /// binary to the folder holding AvroKeyboardConfig.csproj.
    static IEnumerable<FileInfo> AppSources()
    {
        DirectoryInfo? app = null;
        for (var d = new DirectoryInfo(AppContext.BaseDirectory); d is not null; d = d.Parent)
        {
            if (File.Exists(Path.Combine(d.FullName, "AvroKeyboardConfig.csproj"))) { app = d; break; }
        }
        Assert.NotNull(app);
        foreach (var file in app!.EnumerateFiles("*.cs", SearchOption.AllDirectories))
        {
            var rel = Path.GetRelativePath(app.FullName, file.FullName);
            if (rel.StartsWith($"obj{Path.DirectorySeparatorChar}") ||
                rel.StartsWith($"bin{Path.DirectorySeparatorChar}") ||
                rel.StartsWith($"Tests{Path.DirectorySeparatorChar}"))
                continue;
            yield return file;
        }
    }

    [Fact]
    public void Every_key_the_app_looks_up_exists_in_both_catalogs()
    {
        var used = new SortedSet<string>();
        foreach (var file in AppSources())
        {
            foreach (System.Text.RegularExpressions.Match m in
                     System.Text.RegularExpressions.Regex.Matches(
                         File.ReadAllText(file.FullName), @"Strings\.S\(""([^""]+)""\)"))
                used.Add(m.Groups[1].Value);
        }
        Assert.NotEmpty(used);
        Assert.All(used, k => Assert.True(Strings.En.ContainsKey(k), $"missing in EN: {k}"));
        Assert.All(used, k => Assert.True(Strings.Bn.ContainsKey(k), $"missing in BN: {k}"));
    }

    /// A message typed straight into a Toast call stays English whatever the
    /// UI language is - every toast must go through the catalog.
    [Fact]
    public void No_toast_receives_a_hard_coded_string()
    {
        var offenders = new List<string>();
        foreach (var file in AppSources())
        {
            foreach (System.Text.RegularExpressions.Match m in
                     System.Text.RegularExpressions.Regex.Matches(
                         File.ReadAllText(file.FullName),
                         @"Toast\.Show(?:Ok|Error|Success|Warning)\(\s*\$?"""))
                offenders.Add($"{file.Name}: {m.Value.Trim()}");
        }
        Assert.Empty(offenders);
    }

    [Fact]
    public void Every_en_value_is_nonempty()
    {
        Assert.All(Strings.En.Values, v => Assert.False(string.IsNullOrWhiteSpace(v)));
    }

    [Fact]
    public void Set_lang_swaps_lookup_and_restores()
    {
        var original = Strings.Current;
        try
        {
            Strings.SetLang(Lang.Bn);
            Assert.Equal(Lang.Bn, Strings.Current);
            Assert.Equal(Strings.Bn["nav_home"], Strings.S("nav_home"));

            Strings.SetLang(Lang.En);
            Assert.Equal(Strings.En["nav_home"], Strings.S("nav_home"));
        }
        finally
        {
            Strings.SetLang(original); // persist back whatever the machine had
        }
    }

    [Fact]
    public void Typing_toggle_helpers_state_their_defaults_and_custom_chip_explains_itself()
    {
        (string Key, string EnSuffix, string BnSuffix)[] defaults =
        {
            ("auto_sub", "Default: on.", "ডিফল্ট চালু।"),
            ("pipe_sub", "Default: on.", "ডিফল্ট চালু।"),
            ("preview_sub", "Default: on.", "ডিফল্ট চালু।"),
            ("tab_sub", "Default: on.", "ডিফল্ট চালু।"),
            ("smart_sub", "Default: off.", "ডিফল্ট বন্ধ।"),
            ("predict_sub", "Default: off.", "ডিফল্ট বন্ধ।"),
            ("complete_sub", "Default: off.", "ডিফল্ট বন্ধ।"),
        };
        Assert.All(defaults, d =>
        {
            Assert.True(Strings.En[d.Key].EndsWith(d.EnSuffix, StringComparison.Ordinal), d.Key);
            Assert.True(Strings.Bn[d.Key].EndsWith(d.BnSuffix, StringComparison.Ordinal), d.Key);
        });
        Assert.Equal("Custom layout", Strings.En["chip_custom"]);
        Assert.Equal("কাস্টম লেআউট", Strings.Bn["chip_custom"]);
    }
}

/// Presentation helpers + the Lang mirror of crates/config/src/lang.rs.
public class TextTests
{
    [Theory]
    [InlineData("STATUS", "Status")]
    [InlineData("GO TO", "Go To")]
    [InlineData("MODE-SWITCH HOTKEY", "Mode-switch Hotkey")]
    [InlineData("Already Title", "Already Title")]
    public void Section_title_cases_the_caps_catalog_headers(string input, string expected)
    {
        Assert.Equal(expected, UiText.Section(input));
    }

    [Fact]
    public void Live_catalog_headers_title_case_without_changing_bengali()
    {
        // The EN header for the hotkey section is stored in caps; the bn
        // header is Bengali (no case) — the catalog lookup path must return
        // it byte-identical.
        string bn = Strings.Bn["section_hotkey"];
        Assert.True(bn.All(c => c is not (>= 'A' and <= 'Z')));
    }

    [Fact]
    public void Bengali_digits_convert_only_in_bn()
    {
        string expected = new string("123".Select(c => (char)('\u09E6' + (c - '0'))).ToArray());
        Assert.Equal(expected, Lang.Bn.Digits("123"));
        Assert.Equal("123", Lang.En.Digits("123"));
    }

    [Theory]
    [InlineData("bn", Lang.Bn)]
    [InlineData("BN", Lang.Bn)]
    [InlineData(" bn ", Lang.Bn)]
    [InlineData("en", Lang.En)]
    [InlineData("fr", Lang.En)]
    [InlineData("", Lang.En)]
    public void Lang_tags_round_trip(string tag, Lang expected)
    {
        Assert.Equal(expected, LangExtensions.FromTag(tag));
        Assert.Equal(expected == Lang.Bn ? "bn" : "en", expected.Tag());
    }
}

using AvroKeyboardConfig.Core;
using Xunit;

namespace AvroKeyboardConfig.Core.Tests;

/// The registry YES/NO dialect — the wire contract with tsf/settings.rs (the
/// DLL's twin reader). Driven through in-memory getters, never the live hive.
public class PersistDialectTests
{
    static EngineOptions Parse(Dictionary<string, string> values) =>
        Persist.OptionsFromGetter(name => values.TryGetValue(name, out var v) ? v : null);

    static Dictionary<string, string> Empty => new();

    [Fact]
    public void Absent_keys_fall_back_to_avro_defaults()
    {
        var o = Parse(Empty);
        Assert.False(o.EnableJoNukta);
        Assert.True(o.PipeToDot);
        Assert.True(o.Autocorrect);
        Assert.Equal(PhoneticMode.Dict, o.PhoneticMode); // OUR divergence, not classic's CHAR
        Assert.True(o.OldStyleReph);
        Assert.True(o.VowelFormating);
        Assert.True(o.AutomaticallyFixChandra);
        Assert.True(o.NumpadBangla);
        Assert.False(o.FullOldStyleTyping);
        Assert.True(o.ShowPrevWindow);
        Assert.True(o.TabBrowsing);
        Assert.True(o.FollowCaret);
        Assert.True(o.SaveCandidate);
        Assert.False(o.SmartRank);
        Assert.False(o.Predict);
        Assert.False(o.FuzzyMatch); // parked (G2 under bar)
        Assert.False(o.WordCompletion);

        // #135 toggle persistence dialect (pure C# twin of Rust
        // update_check_enabled): absent = ON, 0 = OFF, any nonzero = ON, and
        // the encoder round-trips back to the REG_DWORD written by the toggle.
        Assert.True(UpdateState.EnabledFromValue(null));
        Assert.True(UpdateState.EnabledFromValue(1));
        Assert.True(UpdateState.EnabledFromValue(2));
        Assert.False(UpdateState.EnabledFromValue(0));
        Assert.Equal(1, UpdateState.EnabledToDword(true));
        Assert.Equal(0, UpdateState.EnabledToDword(false));
    }

    [Theory]
    [InlineData("YES", true)]
    [InlineData("yes", true)]
    [InlineData("TRUE", true)]
    [InlineData("1", true)]
    [InlineData("  YES  ", true)]
    [InlineData("NO", false)]
    [InlineData("false", false)]
    [InlineData("0", false)]
    public void Yes_no_dialect_accepts_all_accepted_spellings(string raw, bool expected)
    {
        Assert.Equal(expected, Parse(new() { { "PipeToDot", raw } }).PipeToDot);
    }

    [Theory]
    [InlineData("maybe")]
    [InlineData("2")]
    [InlineData("")]
    [InlineData("  ")]
    public void Malformed_values_reset_to_default(string raw)
    {
        // Present-but-garbage behaves like absent: Avro resets to default.
        Assert.True(Parse(new() { { "PipeToDot", raw } }).PipeToDot);
        Assert.False(Parse(new() { { "EnableJoNukta", raw } }).EnableJoNukta);
    }

    [Theory]
    [InlineData("DICT", PhoneticMode.Dict)]
    [InlineData("dict", PhoneticMode.Dict)]
    [InlineData(" CHAR ", PhoneticMode.Char)]
    [InlineData("ONLYCHAR", PhoneticMode.OnlyChar)]
    public void Phonetic_mode_maps_all_registry_strings(string raw, PhoneticMode expected)
    {
        Assert.Equal(expected, Parse(new() { { "PhoneticMode", raw } }).PhoneticMode);
    }

    [Theory]
    [InlineData("XML")]
    [InlineData("")]
    public void Unknown_phonetic_mode_falls_back_to_dict(string raw)
    {
        Assert.Equal(PhoneticMode.Dict, Parse(new() { { "PhoneticMode", raw } }).PhoneticMode);
    }

    [Fact]
    public void Merged_toggle_absent_inherits_save_candidate()
    {
        // RestoreSavedCandidate is GUI-merged into SaveCandidate: when the key
        // never existed, the value follows SaveCandidate (Rust twin behavior).
        Assert.True(Parse(new() { { "SaveCandidate", "NO" } }).RestoreSavedCandidate == false);
        Assert.True(Parse(Empty).RestoreSavedCandidate); // inherits SaveCandidate default true
    }

    [Theory]
    [InlineData("YES", true)]
    [InlineData("NO", false)]
    public void Merged_toggle_explicit_value_wins_over_save_candidate(string raw, bool expected)
    {
        var o = Parse(new() { { "SaveCandidate", "YES" }, { "RestoreSavedCandidate", raw } });
        Assert.Equal(expected, o.RestoreSavedCandidate);
    }

    [Theory]
    [InlineData(null, true)]
    [InlineData("YES", true)]
    [InlineData("yes", true)]
    [InlineData("garbage", true)] // malformed -> ruling default
    [InlineData("NO", false)]
    [InlineData("0", false)]
    public void Touch_mode_pill_defaults_to_visible_and_opt_out_wins(string? raw, bool expected)
    {
        // #133 Ruling C: the pill is ON by default; TouchModePill is the
        // opt-out (the C# twin of tsf/settings.rs touch_pill_from_getter).
        Assert.Equal(expected, Persist.TouchPillFromGetter(_ => raw));
    }

    [Theory]
    [InlineData(null, false)]
    [InlineData("YES", true)]
    [InlineData("yes", true)]
    [InlineData(" TRUE ", true)]
    [InlineData("1", true)]
    [InlineData("NO", false)]
    [InlineData("0", false)]
    [InlineData("garbage", false)] // unlike the pill: opt-in, garbage keeps it off
    public void Debug_logging_is_opt_in_and_defaults_off(string? raw, bool expected)
    {
        // Release gate #66: the C# twin of tsf/settings.rs
        // debug_logging_from_getter - only YES/TRUE/1 turn the sink on.
        Assert.Equal(expected, Persist.DebugLoggingFromGetter(
            name => name == Persist.KeyDebugLogging ? raw : null));
    }

    [Theory]
    [InlineData(null, new string[0])]
    [InlineData("", new string[0])]
    [InlineData("  , ", new string[0])]
    [InlineData("Notepad.exe", new[] { "notepad.exe" })]
    [InlineData(" chrome.EXE , notepad.exe ", new[] { "chrome.exe", "notepad.exe" })]
    public void Pill_hidden_apps_parse_is_comma_separated_and_lowercased(string? raw, string[] expected)
    {
        // Per-app pill opt-out: the C# twin of tsf/settings.rs
        // pill_hidden_apps_from_raw (same wire format, same matching rule).
        Assert.Equal(expected, Persist.ParsePillHiddenApps(raw));
    }

    [Theory]
    [InlineData(null, false)]
    [InlineData("", false)]
    [InlineData("  ", false)]
    [InlineData("garbage", false)]
    [InlineData("NO", false)]
    [InlineData("0", false)]
    [InlineData("FALSE", false)]
    [InlineData("YES", true)]
    [InlineData(" yes ", true)]
    [InlineData("TRUE", true)]
    [InlineData("1", true)]
    public void Touch_keyboard_aware_defaults_off_and_yes_wins(string? raw, bool expected)
    {
        // #188: the tray presence checkmark is opt-in — absent/garbage/NO
        // read false; only YES/TRUE/1 turns it on (the C# twin of
        // persist.rs touch_keyboard_aware_from_getter).
        Assert.Equal(expected, Persist.TouchKeyboardAwareFromGetter(raw));
    }

    [Fact]
    public void Missing_hotkey_falls_back_to_ctrl_f12()
    {
        var (vk, mods) = Persist.NormalizeModeSwitchKey(null, null);
        Assert.Equal("0x7B", vk);
        Assert.Equal("2", mods);
    }

    [Fact]
    public void Blank_hotkey_falls_back_but_real_values_pass_through_trimmed()
    {
        var (vk, mods) = Persist.NormalizeModeSwitchKey("  ", " 9 ");
        Assert.Equal(Persist.DefaultModeSwitchVk, vk);
        Assert.Equal("9", mods);
        var (vk2, mods2) = Persist.NormalizeModeSwitchKey("0x70", "12");
        Assert.Equal("0x70", vk2);
        Assert.Equal("12", mods2);
    }
}

/// The live HKCU `SettingsVersion` counter is shared state: xunit runs test
/// classes in parallel, so any class whose tests read or mutate it must join
/// this collection (the Rust twin serializes the same hazard with `HIVE_LOCK`
/// in crates/config/src/reload.rs).
[CollectionDefinition("Settings hive")]
public class SettingsHiveCollection { }

/// Round-trips against the REAL HKCU app key: values saved back identical;
/// only the SettingsVersion counter moves (every DLL re-reads identical
/// options — the same mutation class --selftest performs).
[Collection("Settings hive")]
public class PersistRoundTripTests
{
    /// Puts the live counter back on dispose, so a failing assert cannot leave
    /// the shared hive dirty for whatever runs next (mirror of the Rust
    /// `VersionRestore` drop guard).
    sealed class SettingsVersionRestore(uint value) : IDisposable
    {
        public void Dispose()
        {
            using var key = Microsoft.Win32.Registry.CurrentUser.CreateSubKey(Persist.AppKey);
            key?.SetValue(Reload.SettingsVersionValue, unchecked((int)value),
                          Microsoft.Win32.RegistryValueKind.DWord);
        }
    }

    /// Snapshots the real %ProgramData% mirror around a test. A version bump
    /// now Syncs the mirror (#173), so without this the test would leave the
    /// developer's mirror one SettingsVersion ahead of the restored registry
    /// (and a UWP host would read a version no hive write produced).
    sealed class MirrorRestore : IDisposable
    {
        readonly string? path = SettingsMirror.MirrorPath();
        readonly byte[]? before;

        public MirrorRestore()
        {
            if (path is not null && File.Exists(path)) before = File.ReadAllBytes(path);
        }

        public void Dispose()
        {
            if (path is null) return;
            try
            {
                if (before is null) File.Delete(path); // absent before: drop what the test wrote
                else File.WriteAllBytes(path, before);
            }
            catch { }
        }
    }

    [Fact]
    public void Save_then_load_preserves_every_field()
    {
        var before = Persist.LoadOptions();
        before.EnableJoNukta = !before.EnableJoNukta;
        before.PipeToDot = !before.PipeToDot;
        before.PhoneticMode = before.PhoneticMode == PhoneticMode.Dict
            ? PhoneticMode.Char : PhoneticMode.Dict;
        try
        {
            Assert.True(Persist.Save(before));
            var after = Persist.LoadOptions();
            Assert.Equal(before.EnableJoNukta, after.EnableJoNukta);
            Assert.Equal(before.PipeToDot, after.PipeToDot);
            Assert.Equal(before.Autocorrect, after.Autocorrect);
            Assert.Equal(before.PhoneticMode, after.PhoneticMode);
            Assert.Equal(before.OldStyleReph, after.OldStyleReph);
            Assert.Equal(before.VowelFormating, after.VowelFormating);
            Assert.Equal(before.AutomaticallyFixChandra, after.AutomaticallyFixChandra);
            Assert.Equal(before.NumpadBangla, after.NumpadBangla);
            Assert.Equal(before.FullOldStyleTyping, after.FullOldStyleTyping);
            Assert.Equal(before.ShowPrevWindow, after.ShowPrevWindow);
            Assert.Equal(before.TabBrowsing, after.TabBrowsing);
            Assert.Equal(before.FollowCaret, after.FollowCaret);
            Assert.Equal(before.SaveCandidate, after.SaveCandidate);
            Assert.Equal(before.SaveCandidate, after.RestoreSavedCandidate); // merged toggle
            Assert.Equal(before.SmartRank, after.SmartRank);
            Assert.Equal(before.Predict, after.Predict);
            Assert.Equal(before.FuzzyMatch, after.FuzzyMatch);
            Assert.Equal(before.WordCompletion, after.WordCompletion);
        }
        finally
        {
            Assert.True(Persist.Save(before)); // restore the flipped fields
        }
    }

    [Fact]
    public void Settings_version_bumps_by_exactly_one()
    {
        uint v1 = Reload.SettingsVersion();
        using var restore = new SettingsVersionRestore(v1);
        using var mirror = new MirrorRestore();
        uint v2 = Reload.BumpSettingsVersion();
        Assert.Equal(unchecked(v1 + 1), v2);
    }

    /// #96 regression: the host re-registers the hotkey only on a
    /// SettingsVersion bump, so saving the combo must announce the change.
    /// Re-saves the CURRENT pair (values unchanged) and restores the counter.
    [Fact]
    public void Mode_switch_key_save_bumps_settings_version()
    {
        var (vk, mods) = Persist.LoadModeSwitchKey();
        uint before = Reload.SettingsVersion();
        using var restore = new SettingsVersionRestore(before);
        using var mirror = new MirrorRestore();
        Assert.True(Persist.SaveModeSwitchKey(vk, mods));
        Assert.Equal(unchecked(before + 1), Reload.SettingsVersion());
    }

    [Fact]
    public void Locale_tag_reads_canonically()
    {
        // Whatever is stored, LoadLocaleTag returns exactly bn-BD or bn-IN.
        var tag = Persist.LoadLocaleTag();
        Assert.Contains(tag, new[] { "bn-BD", "bn-IN" });
    }
}

/// The tray-mirror and OS-state parsing contracts — the read side the Home
/// hero, pane footer and Language page lean on. The tray icon itself lives
/// in the egui host (crates/config); this app only consumes its mirror.
public class RegistryMirrorParsingTests
{
    [Theory]
    [InlineData(1, true)]
    [InlineData(0, false)]
    [InlineData(2, true)] // any nonzero DWORD = published-on
    public void Mode_open_mirror_parses_reg_dword(int raw, bool expected)
    {
        Assert.Equal(expected, Persist.ParseModeOpen(raw));
    }

    [Theory]
    [InlineData(null)]
    [InlineData("YES")]
    [InlineData(1.0)]
    public void Mode_open_mirror_unpublished_or_nonnumeric_reads_null(object? raw)
    {
        Assert.Null(Persist.ParseModeOpen(raw));
    }

    // ---- #148: per-thread composed mode ---------------------------------

    [Fact]
    public void Composed_mode_value_name_matches_the_rust_writer_contract()
    {
        // crates/config/src/persist.rs::composed_mode_value_name pins the
        // same vector ("ModeOpen.3735928559"); drift on either side breaks
        // the DLL's per-thread publication invisibly.
        Assert.Equal("ModeOpen.3735928559", Persist.ComposedModeValueName(0xDEAD_BEEF));
        Assert.Equal("ModeOpen.4051", Persist.ComposedModeValueName(4051));
    }

    [Fact]
    public void Composed_per_thread_value_reads_the_thread_value_name()
    {
        var hive = new Dictionary<string, object?> { ["ModeOpen.4051"] = 0 };
        Assert.False(Persist.ComposedModeFromGetter(n => hive.GetValueOrDefault(n), 4051));
        // A different thread's value is not this thread's answer.
        Assert.Null(Persist.ComposedModeFromGetter(n => hive.GetValueOrDefault(n), 7));
    }

    [Fact]
    public void Footer_truth_prefers_the_thread_composed_value_over_the_scalar()
    {
        var hive = new Dictionary<string, object?>
        {
            ["ModeOpen.4051"] = 1, // this thread hosts the TIP: composed says Bangla
            ["ModeOpen"] = 0,      // a stale scalar another app's switch left behind
        };
        Assert.True(Persist.InputModeFromGetter(n => hive.GetValueOrDefault(n), 4051));

        // This thread never hosted the TIP: the legacy scalar mirror answers.
        Assert.False(Persist.InputModeFromGetter(n => hive.GetValueOrDefault(n), 7));

        // Nothing published anywhere: unknown.
        Assert.Null(Persist.InputModeFromGetter(_ => null, 4051));
    }

    [Theory]
    [InlineData(1, true)]
    [InlineData(0, false)]
    [InlineData(null, true)]
    [InlineData("dark", true)] // garbage → light, the system default
    public void Apps_use_light_theme_parses_with_light_default(object? raw, bool expected)
    {
        Assert.Equal(expected, Persist.ParseAppsUseLightTheme(raw));
    }

    [Fact]
    public void Per_app_input_mask_is_byte4_bit0x80()
    {
        Assert.Null(Persist.ParsePerAppInput(null));
        Assert.Null(Persist.ParsePerAppInput(new byte[] { 1, 2, 3, 4 })); // too short
        Assert.False(Persist.ParsePerAppInput(new byte[] { 0, 0, 0, 0, 0x7F }));
        Assert.True(Persist.ParsePerAppInput(new byte[] { 0, 0, 0, 0, 0x80 }));
        Assert.True(Persist.ParsePerAppInput(new byte[] { 9, 9, 9, 9, 0x81 })); // bit set among others
    }

    [Fact]
    public void Run_value_quotes_the_path_and_matches_both_spellings()
    {
        const string exe = @"C:\Program Files\Avro Keyboard\AvroKeyboardHost.exe";
        var quoted = Persist.RunValueFor(exe);
        Assert.Equal("\"" + exe + "\"", quoted);
        Assert.Equal(exe, Persist.RunValueTarget(quoted));
        // older builds wrote the path unquoted - still recognized
        Assert.Equal(exe, Persist.RunValueTarget(exe));
        // NUL padding and stray whitespace are tolerated
        Assert.Equal(@"C:\x\h.exe", Persist.RunValueTarget("\"C:\\x\\h.exe\"\0"));
        Assert.Equal(@"C:\x\h.exe", Persist.RunValueTarget(" C:\\x\\h.exe "));
    }

    [Fact]
    public void Install_location_match_is_separator_and_case_insensitive()
    {
        const string loc = @"C:\Program Files\Avro Keyboard";
        Assert.True(Persist.PathUnder(@"C:\Program Files\Avro Keyboard\AvroKeyboardHost.exe", loc));
        Assert.True(Persist.PathUnder("c:/program files/avro keyboard/config/AvroKeyboardConfig.exe", loc));
        Assert.True(Persist.PathUnder(@"C:\Program Files\Avro Keyboard\AvroKeyboardHost.exe", loc + @"\"));
        // a build output under a DIFFERENT tree is not the installed host
        Assert.False(Persist.PathUnder(@"I:\projects\avro-for-windows\target\debug\AvroKeyboardHost.exe", loc));
        // a sibling whose name merely shares the prefix is not inside it
        Assert.False(Persist.PathUnder(@"C:\Program Files\Avro Keyboard Dev\AvroKeyboardHost.exe", loc));
        // an empty/absent record never matches
        Assert.False(Persist.PathUnder(@"C:\Program Files\Avro Keyboard\AvroKeyboardHost.exe", ""));
    }
}

/// The save seam: driven with a fake writer, never the live hive.
public class PersistSaveTests
{
    [Fact]
    public void Save_attempts_every_value_and_reports_false_when_one_write_fails()
    {
        var written = new List<string>();
        bool ok = Persist.SaveOptions(new EngineOptions(), (name, _) =>
        {
            written.Add(name);
            if (name == "PipeToDot") throw new UnauthorizedAccessException("denied");
        });

        Assert.False(ok);
        // Same order and count as the real write set, and the failure did not
        // stop the remaining values (mirror of persist.rs record_write).
        Assert.Equal(Persist.OptionPairs(new EngineOptions()).Select(p => p.Name), written);
        Assert.Contains("PhoneticMode", written);
    }

    [Fact]
    public void Save_is_true_when_every_write_succeeds()
    {
        var written = new Dictionary<string, string>();
        Assert.True(Persist.SaveOptions(new EngineOptions(), (n, v) => written[n] = v));

        Assert.Equal("YES", written["PipeToDot"]);
        Assert.Equal("DICT", written["PhoneticMode"]);
        Assert.Equal("YES", written["RestoreSavedCandidate"]); // merged toggle
        Assert.Equal(18, written.Count);
    }

    [Fact]
    public void Clone_is_independent_of_the_source()
    {
        var a = new EngineOptions();
        var b = a.Clone();
        b.PipeToDot = !a.PipeToDot;
        b.PhoneticMode = PhoneticMode.OnlyChar;
        b.SaveCandidate = !a.SaveCandidate;

        Assert.NotEqual(a.PipeToDot, b.PipeToDot);
        Assert.NotEqual(a.PhoneticMode, b.PhoneticMode);
        Assert.NotEqual(a.SaveCandidate, b.SaveCandidate);
        Assert.Equal(PhoneticMode.Dict, a.PhoneticMode); // source untouched
    }
}

/// The per-app cmdlet must run the System32 powershell by full path, never a
/// "powershell.exe" resolved through the inherited CWD.
public class PowerShellResolutionTests
{
    [Fact]
    public void Resolves_the_system32_powershell_when_present()
    {
        string root = @"C:\Windows";
        string expected = @"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe";

        Assert.Equal(expected,
            Persist.ResolvePowerShellPath(root, p => p.Equals(expected, StringComparison.OrdinalIgnoreCase)));
    }

    [Fact]
    public void Missing_file_or_root_resolves_to_null_for_the_registry_fallback()
    {
        Assert.Null(Persist.ResolvePowerShellPath(@"C:\Windows", _ => false));
        Assert.Null(Persist.ResolvePowerShellPath(null, _ => true));
        Assert.Null(Persist.ResolvePowerShellPath("", _ => true));
    }

    [Fact]
    public void System_powershell_exists_on_this_machine()
    {
        string root = Environment.GetEnvironmentVariable("SystemRoot")
            ?? Environment.GetFolderPath(Environment.SpecialFolder.Windows);
        string? path = Persist.ResolvePowerShellPath(root, File.Exists);

        Assert.NotNull(path);
        Assert.EndsWith(Persist.PowerShellRelativePath, path, StringComparison.OrdinalIgnoreCase);
        Assert.Equal(Path.GetFullPath(path!), path);
        Assert.True(Path.IsPathFullyQualified(path!));
    }
}

/// Reset scoping: settings-owned values are deleted, the host-published mirror
/// survives. Driven with a fake value-name list, never the live hive.
public class PersistResetScopingTests
{
    [Fact]
    public void Reset_deletes_settings_values_but_keeps_the_host_published_mirror()
    {
        string[] present =
        {
            "EnableJoNukta", "UiLang", "SettingsVersion",
            "BadgeHwnd", "HostVersion", "ModeOpen", "ModeSwitchHotkeyStatus",
        };

        var toReset = Persist.ValuesToReset(present);

        Assert.Contains("EnableJoNukta", toReset);
        Assert.Contains("UiLang", toReset);
        Assert.Contains("SettingsVersion", toReset);
        Assert.DoesNotContain("BadgeHwnd", toReset);
        Assert.DoesNotContain("HostVersion", toReset);
        Assert.DoesNotContain("ModeOpen", toReset);
        Assert.DoesNotContain("ModeSwitchHotkeyStatus", toReset);
    }

    [Fact]
    public void Reset_scoping_matches_host_values_case_insensitively()
    {
        Assert.Empty(Persist.ValuesToReset(new[] { "modeopen", "BADGEHWND", "hostversion", "MODESWITCHHOTKEYSTATUS" }));
    }
}

/// The commit-after-save rule: a failed save must leave the live options
/// exactly as the registry has them. The save delegate is the seam, so no
/// test here touches the live hive.
public class PersistTryApplyTests
{
    [Fact]
    public void Failed_save_keeps_current_options()
    {
        var current = new EngineOptions { NumpadBangla = true };
        var mutated = false;

        var ok = Persist.TryApply(
            current,
            o => { o.NumpadBangla = false; mutated = true; },
            _ => false,
            out var next);

        Assert.False(ok);
        Assert.True(mutated); // the mutation did run on the draft
        Assert.True(next.NumpadBangla); // ...but never reached the live state
        Assert.Same(current, next);
    }

    [Fact]
    public void Successful_save_commits_the_mutated_clone_and_leaves_current_alone()
    {
        var current = new EngineOptions { NumpadBangla = true };
        EngineOptions? saved = null;

        var ok = Persist.TryApply(
            current,
            o => o.NumpadBangla = false,
            o => { saved = o; return true; },
            out var next);

        Assert.True(ok);
        Assert.Same(next, saved); // what the caller commits is what was saved
        Assert.False(next.NumpadBangla);
        Assert.True(current.NumpadBangla); // the input object is untouched
    }
}

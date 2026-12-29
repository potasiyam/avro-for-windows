using System.Runtime.InteropServices;
using AvroKeyboardConfig.Core;
using Xunit;

namespace AvroKeyboardConfig.Core.Tests;

/// Pure helpers of the Troubleshoot page's checks. The live probes are registry/
/// process reads covered by the sandbox e2e; these pin the decision logic.
[Collection("Strings language")]
public class TroubleshootChecksTests
{
    [Fact]
    public void OtherTag_flips_the_selected_locale()
    {
        Assert.Equal("bn-IN", TroubleshootChecks.OtherTag("bn-BD"));
        Assert.Equal("bn-BD", TroubleshootChecks.OtherTag("bn-IN"));
    }

    [Fact]
    public void OtherTag_defaults_to_bn_bd_and_trims_like_the_rust_twin()
    {
        // input_list.rs::other_tag: trim first, anything unknown means bn-BD.
        Assert.Equal("bn-BD", TroubleshootChecks.OtherTag("  bn-IN  "));
        Assert.Equal("bn-BD", TroubleshootChecks.OtherTag("garbage"));
        Assert.Equal("bn-BD", TroubleshootChecks.OtherTag(""));
        Assert.Equal("bn-BD", TroubleshootChecks.OtherTag(null));
    }

    [Fact]
    public void Bangla_langid_matches_the_rust_twin()
    {
        // tsf/active.rs::langid_is_bangla: bn-BD, bn-IN; never en-US.
        Assert.True(TroubleshootChecks.IsBanglaLangid(0x0845));
        Assert.True(TroubleshootChecks.IsBanglaLangid(0x0445));
        Assert.False(TroubleshootChecks.IsBanglaLangid(0x0409));
        Assert.False(TroubleshootChecks.IsBanglaLangid(0x0000));
    }

    [Fact]
    public void Typing_verdict_requires_the_expected_word()
    {
        Assert.Equal(Health.Status.Ok, TroubleshootChecks.TypingVerdict("\u0986\u09AE\u09BF", "\u0986\u09AE\u09BF"));
        Assert.Equal(Health.Status.Fail, TroubleshootChecks.TypingVerdict("ami", "\u0986\u09AE\u09BF"));
        Assert.Equal(Health.Status.Fail, TroubleshootChecks.TypingVerdict("", "\u0986\u09AE\u09BF"));
    }

    [Fact]
    public void Title_readback_strips_notepad_chrome_and_dirty_marker()
    {
        Assert.Equal("ami", TypingSelfTest.TitleAfterProbe("*ami - Notepad"));
        Assert.Equal("\u0986\u09AE\u09BF", TypingSelfTest.TitleAfterProbe("*\u0986\u09AE\u09BF - Notepad"));
        // Untitled / no separator: the whole title, minus a dirty marker.
        Assert.Equal("Untitled", TypingSelfTest.TitleAfterProbe("*Untitled"));
        Assert.Equal("Notepad", TypingSelfTest.TitleAfterProbe("Notepad"));
    }

    [Fact]
    public void InputProfile_layout_matches_the_native_struct()
    {
        // TF_INPUTPROCESSORPROFILE: 4 + 2 + pad2 + 16 + 16 + 16 + 8 (x64) = 64.
        // A wrong size would corrupt the stack when the vtable slot writes
        // through the out parameter.
        Assert.Equal(64, Marshal.SizeOf<SwitchInterop.InputProfile>());
    }

    [Fact]
    public void ActiveRow_maps_the_session_profile_honestly()
    {
        var avro = new SwitchInterop.InputProfile { Clsid = SwitchInterop.ClsidAvro, Langid = 0x0845 };
        var r = TroubleshootChecks.ActiveRow((0, avro));
        Assert.Equal(Health.Status.Ok, r.Status);
        Assert.Equal(Strings.S("troubleshoot_active_bangla"), r.Detail);

        // Avro selected but English mode: informative, not a fault.
        var en = avro with { Langid = 0x0409 };
        r = TroubleshootChecks.ActiveRow((0, en));
        Assert.Equal(Health.Status.Ok, r.Status);
        Assert.Equal(Strings.S("troubleshoot_active_english"), r.Detail);

        // A foreign Bangla TIP competing: warn.
        var foreign = en with { Clsid = Guid.NewGuid(), Langid = 0x0845 };
        r = TroubleshootChecks.ActiveRow((0, foreign));
        Assert.Equal(Health.Status.Warn, r.Status);
        Assert.Equal(Strings.S("troubleshoot_active_competitor"), r.Detail);

        // Plain English keyboard: normal state, Ok.
        r = TroubleshootChecks.ActiveRow((0, en with { Clsid = Guid.NewGuid() }));
        Assert.Equal(Health.Status.Ok, r.Status);

        // Query failure: Unknown, never Ok.
        r = TroubleshootChecks.ActiveRow((unchecked((int)0x80004005), default));
        Assert.Equal(Health.Status.Unknown, r.Status);

        // S_FALSE = "no active profile" - a valid answer, not a failure.
        r = TroubleshootChecks.ActiveRow((1, default));
        Assert.Equal(Health.Status.Ok, r.Status);
        Assert.Equal(Strings.S("troubleshoot_active_none"), r.Detail);
    }

    [Fact]
    public void NextStep_only_for_rows_that_need_attention()
    {
        // Ok and Unknown stay silent; Fail/Warn on a known row names the step.
        Assert.Null(TroubleshootChecks.NextStep("input_list", Health.Status.Ok));
        Assert.Null(TroubleshootChecks.NextStep("input_list", Health.Status.Unknown));
        Assert.NotNull(TroubleshootChecks.NextStep("input_list", Health.Status.Fail));
        Assert.NotNull(TroubleshootChecks.NextStep("host", Health.Status.Fail));
        // Rows without a repair guidance stay silent even when they fail.
        Assert.Null(TroubleshootChecks.NextStep("legacy", Health.Status.Warn));
    }

    [Fact]
    public void Languages_prune_drops_the_tag_and_empty_entries()
    {
        // The REG_MULTI_SZ terminator comes back as trailing empty strings;
        // writing them back once appends empties to the user's list forever.
        Assert.Equal(new[] { "en-US" },
            InputListCleanup.LanguagesWithout(new[] { "en-US", "bn-BD", "", "" }, "bn-BD"));
        Assert.Empty(InputListCleanup.LanguagesWithout(new[] { "bn-BD", "" }, "bn-BD"));
        // A different tag is never dropped.
        Assert.Equal(new[] { "en-US", "bn-BD" },
            InputListCleanup.LanguagesWithout(new[] { "en-US", "bn-BD" }, "bn-IN"));
    }

    [Fact]
    public void Hotkey_conflict_only_from_a_well_formed_failed_status()
    {
        // "{vk}|{mods}|{ok}|{settings_version}"
        Assert.True(TroubleshootChecks.HotkeyConflict("123|2|0|57"));
        Assert.False(TroubleshootChecks.HotkeyConflict("123|2|1|57"));
        // No evidence: absent, garbage, wrong field count.
        Assert.False(TroubleshootChecks.HotkeyConflict(null));
        Assert.False(TroubleshootChecks.HotkeyConflict(""));
        Assert.False(TroubleshootChecks.HotkeyConflict("123|2|0"));
        Assert.False(TroubleshootChecks.HotkeyConflict("x|y|z|w"));
    }

    [Fact]
    public void Version_skew_needs_both_versions_and_a_difference()
    {
        Assert.True(TroubleshootChecks.VersionSkew("0.0.1-alpha.9", "0.0.1-alpha.10"));
        Assert.False(TroubleshootChecks.VersionSkew("0.0.1-alpha.10", " 0.0.1-alpha.10 "));
        // One side unknown is no evidence either way.
        Assert.False(TroubleshootChecks.VersionSkew(null, "0.0.1-alpha.10"));
        Assert.False(TroubleshootChecks.VersionSkew("0.0.1-alpha.10", ""));
    }

    [Fact]
    public void Report_is_one_line_per_row()
    {
        var rows = new[]
        {
            new TroubleshootRow("a", "Host process", Health.Status.Ok, "running"),
            new TroubleshootRow("b", "Input list", Health.Status.Fail, "missing"),
        };
        var lines = TroubleshootChecks.Report(rows).Split(Environment.NewLine);
        Assert.Equal(2, lines.Length);
        Assert.StartsWith("[Ok] Host process: running", lines[0]);
        Assert.StartsWith("[Fail] Input list: missing", lines[1]);
    }

    [Fact]
    public void ActionFor_offers_the_same_verbs_as_the_old_home_rows()
    {
        Assert.Equal(Strings.S("btn_copy_fix"), TroubleshootChecks.ActionFor("registration", Health.Status.Fail));
        Assert.Equal(Strings.S("btn_repair"), TroubleshootChecks.ActionFor("input_list", Health.Status.Fail));
        Assert.Equal(Strings.S("btn_open"), TroubleshootChecks.ActionFor("dictionary", Health.Status.Ok));
        // The runtime rows the app can fix itself.
        Assert.Equal(Strings.S("btn_start_host"), TroubleshootChecks.ActionFor("host", Health.Status.Fail));
        Assert.Equal(Strings.S("btn_close_legacy"), TroubleshootChecks.ActionFor("legacy", Health.Status.Warn));
        Assert.Equal(Strings.S("btn_open_folder"), TroubleshootChecks.ActionFor("user_dict", Health.Status.Fail));
        // No action when the row is healthy.
        Assert.Null(TroubleshootChecks.ActionFor("registration", Health.Status.Ok));
        Assert.Null(TroubleshootChecks.ActionFor("host", Health.Status.Ok));
    }
}

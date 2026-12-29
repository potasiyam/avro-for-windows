using AvroKeyboardConfig.Core;
using Xunit;

namespace AvroKeyboardConfig.Core.Tests;

/// Pure helpers of the Doctor page's checks. The live probes are registry/
/// process reads covered by the sandbox e2e; these pin the decision logic.
[Collection("Strings language")]
public class DoctorChecksTests
{
    [Fact]
    public void OtherTag_flips_the_selected_locale()
    {
        Assert.Equal("bn-IN", DoctorChecks.OtherTag("bn-BD"));
        Assert.Equal("bn-BD", DoctorChecks.OtherTag("bn-IN"));
    }

    [Fact]
    public void OtherTag_defaults_to_bn_bd_and_trims_like_the_rust_twin()
    {
        // input_list.rs::other_tag: trim first, anything unknown means bn-BD.
        Assert.Equal("bn-BD", DoctorChecks.OtherTag("  bn-IN  "));
        Assert.Equal("bn-BD", DoctorChecks.OtherTag("garbage"));
        Assert.Equal("bn-BD", DoctorChecks.OtherTag(""));
        Assert.Equal("bn-BD", DoctorChecks.OtherTag(null));
    }

    [Fact]
    public void Bangla_langid_matches_the_rust_twin()
    {
        // tsf/active.rs::langid_is_bangla: bn-BD, bn-IN; never en-US.
        Assert.True(DoctorChecks.IsBanglaLangid(0x0845));
        Assert.True(DoctorChecks.IsBanglaLangid(0x0445));
        Assert.False(DoctorChecks.IsBanglaLangid(0x0409));
        Assert.False(DoctorChecks.IsBanglaLangid(0x0000));
    }

    [Fact]
    public void Typing_verdict_requires_the_expected_word()
    {
        Assert.Equal(Health.Status.Ok, DoctorChecks.TypingVerdict("\u0986\u09AE\u09BF", "\u0986\u09AE\u09BF"));
        Assert.Equal(Health.Status.Fail, DoctorChecks.TypingVerdict("ami", "\u0986\u09AE\u09BF"));
        Assert.Equal(Health.Status.Fail, DoctorChecks.TypingVerdict("", "\u0986\u09AE\u09BF"));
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
    public void Report_is_one_line_per_row()
    {
        var rows = new[]
        {
            new DoctorRow("a", "Host process", Health.Status.Ok, "running"),
            new DoctorRow("b", "Input list", Health.Status.Fail, "missing"),
        };
        var lines = DoctorChecks.Report(rows).Split(Environment.NewLine);
        Assert.Equal(2, lines.Length);
        Assert.StartsWith("[Ok] Host process: running", lines[0]);
        Assert.StartsWith("[Fail] Input list: missing", lines[1]);
    }

    [Fact]
    public void ActionFor_offers_the_same_verbs_as_the_old_home_rows()
    {
        Assert.Equal(Strings.S("btn_copy_fix"), DoctorChecks.ActionFor("registration", Health.Status.Fail));
        Assert.Equal(Strings.S("btn_repair"), DoctorChecks.ActionFor("input_list", Health.Status.Fail));
        Assert.Equal(Strings.S("btn_open"), DoctorChecks.ActionFor("dictionary", Health.Status.Ok));
        // No action when the row is healthy or informational.
        Assert.Null(DoctorChecks.ActionFor("registration", Health.Status.Ok));
        Assert.Null(DoctorChecks.ActionFor("host", Health.Status.Fail));
    }
}

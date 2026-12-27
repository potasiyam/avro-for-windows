using AvroKeyboardConfig.Core;
using Xunit;

namespace AvroKeyboardConfig.Core.Tests;

/// Footer hotkey hint (#107): the combo switches TO the opposite of the
/// current input mode; unknown mode → neutral wording.
[Collection("Strings language")]
public class FooterHintTests
{
    [Theory]
    [InlineData(true, "footer_switches_to_english_fmt")]
    [InlineData(false, "footer_switches_to_bangla_fmt")]
    [InlineData(null, "footer_switches_mode_fmt")]
    public void KeyFor_picks_the_target_of_the_switch(bool? banglaActive, string expected)
        => Assert.Equal(expected, FooterHint.KeyFor(banglaActive));

    [Fact]
    public void For_en_says_what_the_combo_switches_to()
    {
        var original = Strings.Current;
        try
        {
            Strings.SetLang(Lang.En);
            Assert.Equal("Ctrl+F12 switches to English", FooterHint.For("Ctrl+F12", true));
            Assert.Equal("Ctrl+F12 switches to Bangla", FooterHint.For("Ctrl+F12", false));
            Assert.Equal("Ctrl+F12 switches input mode", FooterHint.For("Ctrl+F12", null));
        }
        finally
        {
            Strings.SetLang(original);
        }
    }

    [Fact]
    public void For_bn_says_what_the_combo_switches_to()
    {
        var original = Strings.Current;
        try
        {
            Strings.SetLang(Lang.Bn);
            Assert.Contains("Ctrl+F12", FooterHint.For("Ctrl+F12", true));
            Assert.Contains("ইংরেজিতে যাবে", FooterHint.For("Ctrl+F12", true));
            Assert.Contains("Ctrl+F12", FooterHint.For("Ctrl+F12", false));
            Assert.Contains("বাংলায় যাবে", FooterHint.For("Ctrl+F12", false));
            Assert.Contains("Ctrl+F12", FooterHint.For("Ctrl+F12", null));
            Assert.Contains("মোড বদলাবে", FooterHint.For("Ctrl+F12", null));
        }
        finally
        {
            Strings.SetLang(original);
        }
    }

    [Fact]
    public void Combo_from_HotkeyFormat_feeds_For()
    {
        var combo = string.Join("+", HotkeyFormat.ComboParts(0x7B, HotkeyFormat.ModCtrl));
        Assert.Equal("Ctrl+F12", combo);

        var original = Strings.Current;
        try
        {
            Strings.SetLang(Lang.En);
            Assert.Equal("Ctrl+F12 switches to English", FooterHint.For(combo, true));
            Assert.Equal("Ctrl+F12 switches to Bangla", FooterHint.For(combo, false));
            Assert.Equal("Ctrl+F12 switches input mode", FooterHint.For(combo, null));
        }
        finally
        {
            Strings.SetLang(original);
        }
    }
}

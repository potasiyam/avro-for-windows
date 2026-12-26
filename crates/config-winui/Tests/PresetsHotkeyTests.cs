using AvroKeyboardConfig.Core;
using Xunit;

namespace AvroKeyboardConfig.Core.Tests;

/// The preset field sets — a 1:1 mirror of crates/config/src/presets.rs. The
/// 8 live fields move per preset; everything else must be left untouched.
public class PresetsTests
{
    [Fact]
    public void Classic_preset_sets_the_documented_field_set()
    {
        var o = new EngineOptions();
        Presets.Apply(o, Preset.Classic);
        Assert.True(o.Autocorrect);
        Assert.False(o.EnableJoNukta);
        Assert.True(o.PipeToDot);
        Assert.True(o.FollowCaret);
        Assert.True(o.ShowPrevWindow);
        Assert.True(o.TabBrowsing);
        Assert.True(o.SaveCandidate);
        Assert.Equal(PhoneticMode.Char, o.PhoneticMode);
    }

    [Fact]
    public void Dict_first_flips_only_the_mode()
    {
        var classic = new EngineOptions();
        Presets.Apply(classic, Preset.Classic);
        var dictFirst = new EngineOptions();
        Presets.Apply(dictFirst, Preset.DictFirst);
        Assert.Equal(PhoneticMode.Dict, dictFirst.PhoneticMode);
        classic.PhoneticMode = PhoneticMode.Dict;
        Assert.Equal(classic.Autocorrect, dictFirst.Autocorrect);
        Assert.Equal(classic.ShowPrevWindow, dictFirst.ShowPrevWindow);
        Assert.Equal(classic.SaveCandidate, dictFirst.SaveCandidate);
    }

    [Fact]
    public void Typewriter_goes_char_only_with_no_suggestion_window()
    {
        var o = new EngineOptions();
        Presets.Apply(o, Preset.Typewriter);
        Assert.Equal(PhoneticMode.OnlyChar, o.PhoneticMode);
        Assert.False(o.ShowPrevWindow);
        Assert.False(o.TabBrowsing);
        Assert.False(o.SaveCandidate);
    }

    [Theory]
    [InlineData(Preset.Classic)]
    [InlineData(Preset.DictFirst)]
    [InlineData(Preset.Typewriter)]
    public void Detect_round_trips_every_preset(Preset preset)
    {
        var probe = new EngineOptions();
        Presets.Apply(probe, preset);
        Assert.Equal(preset, Presets.Detect(probe));
    }

    [Fact]
    public void Custom_options_detect_as_null()
    {
        var o = new EngineOptions();
        Presets.Apply(o, Preset.Classic);
        o.PipeToDot = false; // one field off the preset grid
        Assert.Null(Presets.Detect(o));
    }

    [Fact]
    public void Apply_never_touches_fixed_layout_flags()
    {
        var o = new EngineOptions { OldStyleReph = false, NumpadBangla = false, SmartRank = true };
        Presets.Apply(o, Preset.DictFirst);
        Assert.False(o.OldStyleReph);
        Assert.False(o.NumpadBangla);
        Assert.True(o.SmartRank);
    }
}

/// Hotkey parse/format — mirror of state.rs combo_parts + gpui_key_to_vk.
public class HotkeyFormatTests
{
    [Fact]
    public void Parse_reads_hex_vk_and_masked_decimal_mods()
    {
        Assert.Equal((0x7Bu, 2u), HotkeyFormat.Parse("0x7B", "2"));
        Assert.Equal((0x70u, 15u), HotkeyFormat.Parse("0x70", "31")); // 31 & 0xF = 15
    }

    [Fact]
    public void Combo_parts_render_in_ctrl_alt_shift_win_order()
    {
        Assert.Equal(new[] { "Ctrl", "F12" }, HotkeyFormat.ComboParts(0x7B, HotkeyFormat.ModCtrl));
        Assert.Equal(
            new[] { "Ctrl", "Alt", "Shift", "Win", "0" },
            HotkeyFormat.ComboParts(0x30,
                HotkeyFormat.ModWin | HotkeyFormat.ModShift | HotkeyFormat.ModAlt | HotkeyFormat.ModCtrl));
        Assert.Equal(new[] { "F1" }, HotkeyFormat.ComboParts(0x70, 0));
    }

    [Theory]
    [InlineData(0x70, "F1")]
    [InlineData(0x87, "F24")]
    [InlineData(0x30, "0")]
    [InlineData(0x39, "9")]
    [InlineData(0x41, "A")]
    [InlineData(0x5A, "Z")]
    [InlineData(0x2C, "0x2C")]
    public void Vk_labels_cover_fkeys_digits_letters_and_hex_fallback(uint vk, string label)
    {
        Assert.Equal(label, HotkeyFormat.VkLabel(vk));
    }

    [Theory]
    [InlineData(0x41, true)]   // A
    [InlineData(0x5A, true)]   // Z
    [InlineData(0x30, true)]   // 0
    [InlineData(0x39, true)]   // 9
    [InlineData(0x70, true)]   // F1
    [InlineData(0x87, true)]   // F24
    [InlineData(0x12, false)]  // Alt — never accepted
    [InlineData(0x2C, false)]  // OEM comma
    [InlineData(0x6A, false)]  // numpad multiply
    [InlineData(0x88, false)]  // F25 — above the range
    public void Accepted_vk_follows_the_letters_digits_fkey_rule(uint vk, bool accepted)
    {
        Assert.Equal(accepted, HotkeyFormat.AcceptedVk(vk) is not null);
    }

    [Theory]
    [InlineData(0x70, true)]   // F1
    [InlineData(0x7B, true)]   // F12 - the classic Avro default
    [InlineData(0x87, true)]   // F24
    [InlineData(0x6F, false)]  // one below F1
    [InlineData(0x88, false)]  // one above F24
    [InlineData(0x41, false)]  // A - a bare letter would be untypeable
    [InlineData(0x30, false)]  // 0
    public void Bare_allowed_only_for_fkeys(uint vk, bool allowed)
    {
        Assert.Equal(allowed, HotkeyFormat.BareAllowed(vk));
    }
}

namespace AvroKeyboardConfig.Core;

/// Mode-switch hotkey formatting/capture (mirror of state.rs combo_parts +
/// gpui_key_to_vk acceptance rules).
public static class HotkeyFormat
{
    public const uint ModAlt = 1, ModCtrl = 2, ModShift = 4, ModWin = 8;

    public static (uint Vk, uint Mods) Parse(string vkHex, string modsDec)
    {
        uint vk = Convert.ToUInt32(vkHex.Trim(), 16);
        uint mods = 0;
        if (uint.TryParse(modsDec.Trim(), out var m))
            mods = m & 0xF;
        return (vk, mods);
    }

    /// Keycap chips in Ctrl, Alt, Shift, Win order + the key.
    public static string[] ComboParts(uint vk, uint mods)
    {
        var parts = new List<string>();
        if ((mods & ModCtrl) != 0) parts.Add("Ctrl");
        if ((mods & ModAlt) != 0) parts.Add("Alt");
        if ((mods & ModShift) != 0) parts.Add("Shift");
        if ((mods & ModWin) != 0) parts.Add("Win");
        parts.Add(VkLabel(vk));
        return parts.ToArray();
    }

    public static string VkLabel(uint vk) => vk switch
    {
        >= 0x70 and <= 0x87 => $"F{vk - 0x70 + 1}",
        >= 0x30 and <= 0x39 => ((char)vk).ToString(),
        >= 0x41 and <= 0x5A => ((char)vk).ToString(),
        _ => $"0x{vk:X}",
    };

    /// The capture box acceptance rule (state.rs::gpui_key_to_vk):
    /// letters, digits, F1–F24. Returns null when the key is rejected. Takes
    /// the raw VK — Core has no WinRT projections (VirtualKey stays UI-side).
    public static uint? AcceptedVk(uint vk) => vk switch
    {
        >= 0x41 and <= 0x5A => vk,
        >= 0x30 and <= 0x39 => vk,
        >= 0x70 and <= 0x87 => vk,
        _ => null,
    };
}

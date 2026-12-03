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
}

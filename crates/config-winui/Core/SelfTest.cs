namespace AvroKeyboardConfig.Core;

/// Live backend verification (run with --selftest). Idempotent by design:
/// saves back exactly what it loaded, so the only mutation is a SettingsVersion
/// bump — which every DLL handles by re-reading identical options.
public static class SelfTest
{
    public static string Run()
    {
        var log = new System.Text.StringBuilder();
        void Line(string s) => log.AppendLine(s);

        // 1. Options round-trip: load → save (identical values) → reload → equal.
        var before = Persist.LoadOptions();
        Line($"load: mode={before.PhoneticMode} autocorrect={before.Autocorrect} preview={before.ShowPrevWindow} smartRank={before.SmartRank}");
        if (!Persist.Save(before)) { Line("FAIL: save returned false"); return log.ToString(); }
        var after = Persist.LoadOptions();
        bool same = before.PhoneticMode == after.PhoneticMode && before.Autocorrect == after.Autocorrect
            && before.ShowPrevWindow == after.ShowPrevWindow && before.SmartRank == after.SmartRank
            && before.SaveCandidate == after.SaveCandidate && before.TabBrowsing == after.TabBrowsing;
        Line($"roundtrip(save->load identical): {(same ? "OK" : "FAIL")}");

        // 2. Version bump (the multi-consumer live-reload signal).
        uint v1 = Reload.SettingsVersion();
        uint v2 = Reload.BumpSettingsVersion();
        Line($"settings version: {v1} -> {v2} ({(v2 == unchecked(v1 + 1) ? "OK" : "FAIL")}) host-event: {Reload.SignalHost()}");

        // 3. Hotkey + language + locale reads.
        var (vk, mods) = Persist.LoadModeSwitchKey();
        Line($"hotkey: vk={vk} mods={mods} ui-lang={Persist.LoadUiLang().Tag()} locale={Persist.LoadLocaleTag()} latin-preedit={Persist.LoadLatinPreedit()}");
        Line($"mode-open-mirror: {Persist.ModeOpen()?.ToString() ?? "not published"} per-app={Persist.PerAppInput()?.ToString() ?? "unreadable"} startup={Persist.StartsWithWindows()}");

        // 4. user.dict parse round-trip.
        var dict = UserDict.Load();
        var dict2 = new UserDict();
        dict2.ImportText(dict.ToFileString());
        bool dictSame = dict.Count == dict2.Count && dict.Entries.SequenceEqual(dict2.Entries);
        Line($"user.dict: {dict.Count} entries, text roundtrip {(dictSame ? "OK" : "FAIL")} path={UserDict.DefaultPath}");

        // 5. Health probes.
        foreach (var p in Health.RunAll(Persist.LoadLocaleTag()))
            Line($"health: {p.Kind} = {p.Status} ({p.Detail})");

        // 6. Preset detect.
        Line($"preset-detect: {Presets.Detect(before)?.ToString() ?? "Custom"}");

        // 7. Parser bridge (parser_capi.dll): the live engine like the GPUI
        //    Playground — 'ami' should yield আমি with the db attached.
        var parsed = ParserEngine.Translate("ami", Persist.LoadOptions());
        Line($"parser: {(parsed is null
            ? $"unavailable ({ParserEngine.LastError ?? "dll not found"})"
            : $"{parsed.Output} + {parsed.Candidates.Count} candidates (db={parsed.Db})")}");

        return log.ToString();
    }
}

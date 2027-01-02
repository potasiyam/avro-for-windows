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

    /// A probe exception must not empty the page: the typing row (the only
    /// entry point to the self-test) survives and the failure itself shows as
    /// an Unknown row - pinned here because the page catch is not testable.
    [Fact]
    public void FailureRows_keep_the_typing_row_and_report_the_error()
    {
        var typing = new TroubleshootRow("typing", "Typing", Health.Status.Unknown, "not run", "Test typing");
        var rows = TroubleshootChecks.FailureRows(new InvalidOperationException("boom"), typing);

        Assert.Equal(2, rows.Count);
        Assert.Same(typing, rows[0]);
        Assert.Equal("checks", rows[1].Key);
        Assert.Equal(Health.Status.Unknown, rows[1].Status);
        Assert.Contains("InvalidOperationException", rows[1].Detail);

        // Constructor run before the typing row exists: still one row, never an empty list.
        var only = TroubleshootChecks.FailureRows(new InvalidOperationException("boom"), null);
        Assert.Single(only);
        Assert.Equal("checks", only[0].Key);
    }

    // ---- #143: probe window selection (HWND diff, pid-safe cleanup) --------

    private static TypingSelfTest.WindowInfo Win(int pid, string title, string className = "Notepad") =>
        new(pid, title, className);

    private static HashSet<int> Pids(params int[] pids) => new(pids);

    [Fact]
    public void SelectProbeWindow_picks_the_new_notepad_hwnd()
    {
        // Win11-tab style: the SECOND window belongs to the SAME pid that
        // already hosted Notepad — the HWND is new, the process is not.
        var before = new Dictionary<long, TypingSelfTest.WindowInfo>
        {
            [1] = Win(100, "doc - Notepad"),
        };
        var after = new Dictionary<long, TypingSelfTest.WindowInfo>(before)
        {
            [2] = Win(100, "Untitled - Notepad"),
        };
        var picked = TypingSelfTest.SelectProbeWindow(before, after, new HashSet<int>(), Pids(100));
        Assert.Equal(new IntPtr(2), picked.Hwnd);
        // The window's pid existed before (same process opened a 2nd window):
        // cleanup must NOT kill it.
        Assert.True(picked.ProcessWasPreExisting);
        Assert.Empty(picked.StartedPids);
    }

    [Fact]
    public void SelectProbeWindow_kills_only_pids_the_probe_started()
    {
        var before = new Dictionary<long, TypingSelfTest.WindowInfo>
        {
            [1] = Win(100, "doc - Notepad"),
        };
        var after = new Dictionary<long, TypingSelfTest.WindowInfo>(before)
        {
            [2] = Win(300, "Untitled - Notepad"), // fresh pid
        };
        var picked = TypingSelfTest.SelectProbeWindow(before, after, new HashSet<int>(), Pids(300));
        Assert.Equal(new int[] { 300 }, picked.StartedPids);
        Assert.False(picked.ProcessWasPreExisting);
    }

    [Fact]
    public void SelectProbeWindow_ignores_non_notepad_new_windows()
    {
        var before = new Dictionary<long, TypingSelfTest.WindowInfo>();
        var after = new Dictionary<long, TypingSelfTest.WindowInfo>
        {
            [5] = Win(500, "Settings", "Windows.UI.Core.CoreWindow"),
        };
        var picked = TypingSelfTest.SelectProbeWindow(before, after, new HashSet<int>(), new HashSet<int>());
        Assert.Equal(IntPtr.Zero, picked.Hwnd);
        Assert.Equal("no_notepad", picked.Reason);
    }

    [Fact]
    public void SelectProbeWindow_reports_no_notepad_when_nothing_changed()
    {
        var before = new Dictionary<long, TypingSelfTest.WindowInfo>
        {
            [1] = Win(100, "doc - Notepad"),
        };
        var picked = TypingSelfTest.SelectProbeWindow(before, before, new HashSet<int>(), new HashSet<int>());
        Assert.Equal(IntPtr.Zero, picked.Hwnd);
        Assert.Equal("no_notepad", picked.Reason);
    }

    [Fact]
    public void SelectProbeWindow_hidden_preexisting_pid_never_killed()
    {
        // Win11 session restore: notepad.exe keeps running with ZERO visible
        // windows, and the launch reuses that pid. The window diff alone says
        // "fresh" - only the before-launch pid snapshot proves it pre-existed,
        // so cleanup must not Kill() the process holding the user's tabs.
        var before = new Dictionary<long, TypingSelfTest.WindowInfo>();
        var after = new Dictionary<long, TypingSelfTest.WindowInfo>
        {
            [7] = Win(400, "Untitled - Notepad"),
        };
        var picked = TypingSelfTest.SelectProbeWindow(before, after, Pids(400), Pids(400));
        Assert.Equal(new IntPtr(7), picked.Hwnd);
        Assert.True(picked.ProcessWasPreExisting);
        Assert.Empty(picked.StartedPids);
    }

    [Fact]
    public void SelectProbeWindow_pid_match_beats_localized_titles()
    {
        // Title/class matching is not language-neutral ("Bloc de notas" would
        // never match "Notepad"); a pid in the before-launch notepad set is a
        // Notepad window no matter what words the title or class carry.
        var before = new Dictionary<long, TypingSelfTest.WindowInfo>();
        var after = new Dictionary<long, TypingSelfTest.WindowInfo>
        {
            [9] = Win(400, "Sans titre", "MaClasse"),
        };
        var picked = TypingSelfTest.SelectProbeWindow(before, after, Pids(400), Pids(400));
        Assert.Equal(new IntPtr(9), picked.Hwnd);
        Assert.True(picked.ProcessWasPreExisting);
        Assert.Empty(picked.StartedPids);
    }

    [Fact]
    public void SelectProbeWindow_hidden_preexisting_pid_is_filtered_from_started()
    {
        // The probe opened a genuinely fresh window (pid 300) while ANOTHER new
        // HWND belongs to a hidden pre-existing Notepad pid (400, session
        // restore) - and it enumerates FIRST. Selection must still prefer the
        // fresh window: taking the pre-existing one would type into and close
        // the user's restored tab. Only the fresh pid may be killed.
        var before = new Dictionary<long, TypingSelfTest.WindowInfo>();
        var after = new Dictionary<long, TypingSelfTest.WindowInfo>
        {
            [3] = Win(400, "restored tab - Notepad"),
            [2] = Win(300, "Untitled - Notepad"),
        };
        var picked = TypingSelfTest.SelectProbeWindow(before, after, Pids(400), Pids(400, 300));
        Assert.Equal(new IntPtr(2), picked.Hwnd);
        Assert.False(picked.ProcessWasPreExisting);
        Assert.Equal(new int[] { 300 }, picked.StartedPids);
    }

    [Fact]
    public void SelectProbeWindow_fresh_pid_still_lands_in_started()
    {
        // A pid known to NEITHER snapshot (nor the pid set) is genuinely ours:
        // StartedPids must keep it so cleanup Kills it, not WM_CLOSEs it.
        var before = new Dictionary<long, TypingSelfTest.WindowInfo>();
        var after = new Dictionary<long, TypingSelfTest.WindowInfo>
        {
            [3] = Win(300, "Untitled - Notepad"),
        };
        var picked = TypingSelfTest.SelectProbeWindow(before, after, Pids(999), Pids(999, 300));
        Assert.Equal(new IntPtr(3), picked.Hwnd);
        Assert.False(picked.ProcessWasPreExisting);
        Assert.Equal(new int[] { 300 }, picked.StartedPids);
    }

    [Fact]
    public void SelectProbeWindow_localized_fresh_window_still_found()
    {
        // Review fix: on a localized Windows a FRESH Notepad window ("Sans
        // titre", non-Notepad class) never matched the title/class heuristic -
        // the pid being a notepad process NOW identifies it.
        var before = new Dictionary<long, TypingSelfTest.WindowInfo>();
        var after = new Dictionary<long, TypingSelfTest.WindowInfo>
        {
            [9] = Win(700, "Sans titre", "MaClasse"),
        };
        var picked = TypingSelfTest.SelectProbeWindow(before, after, new HashSet<int>(), Pids(700));
        Assert.Equal(new IntPtr(9), picked.Hwnd);
        Assert.False(picked.ProcessWasPreExisting);
        Assert.Equal(new int[] { 700 }, picked.StartedPids);
    }

    [Fact]
    public void SelectProbeWindow_started_pid_without_window_is_still_cleaned()
    {
        // Review fix: a process the probe started may have no visible window
        // (yet) - StartedPids comes from the name snapshot, so cleanup can
        // still kill it instead of leaking the process.
        var before = new Dictionary<long, TypingSelfTest.WindowInfo>();
        var after = new Dictionary<long, TypingSelfTest.WindowInfo>
        {
            [3] = Win(300, "Untitled - Notepad"),
        };
        var picked = TypingSelfTest.SelectProbeWindow(before, after, new HashSet<int>(), Pids(300, 500));
        Assert.Equal(new IntPtr(3), picked.Hwnd);
        Assert.Equal(new int[] { 300, 500 }, picked.StartedPids);
    }

    [Fact]
    public void ChordPlan_holds_the_modifier_until_the_key_is_up()
    {
        // Two separate Taps would release Ctrl before A is sent - the plan must
        // be Ctrl down, A down, A up, Ctrl up, in ONE batch, in that order.
        var plan = TypingSelfTest.ChordPlan(new ushort[] { 0x11, 0x41 });
        Assert.Equal(new (ushort, bool)[] { (0x11, false), (0x41, false), (0x41, true), (0x11, true) }, plan);
        // A single key is just down then up.
        Assert.Equal(new (ushort, bool)[] { (0x2E, false), (0x2E, true) }, TypingSelfTest.ChordPlan(new ushort[] { 0x2E }));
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
        // TF_INPUTPROCESSORPROFILE: 4 + 2 + pad2 + 16 + 16 + 16 + 8 + 4 +
        // pad4 + 8 + 4 + pad4 (x64) = 88. A wrong size would corrupt the stack
        // when the vtable slot writes through the out parameter.
        Assert.Equal(88, Marshal.SizeOf<SwitchInterop.InputProfile>());
    }

    [Fact]
    public void TargetHkl_prefers_avros_own_layout_for_the_same_langid()
    {
        static SwitchInterop.InputProfile Prof(IntPtr hkl, Guid clsid) => new()
        {
            ProfileType = 1,
            Langid = 0x0845,
            Clsid = clsid,
            GuidProfile = SwitchInterop.ProfileAvro,
            Hkl = hkl,
        };
        // An HKL's LOW word is the langid (the high word is the layout handle).
        var scanned = new IntPtr(0x00010845);
        // Avro active + its own same-langid layout wins.
        Assert.Equal(new IntPtr(0x00020845),
            TypingSelfTest.TargetHkl((0, Prof(new IntPtr(0x00020845), SwitchInterop.ClsidAvro)), scanned, 0x0845));
        // A foreign-language or absent profile layout falls back to the scan.
        Assert.Equal(scanned,
            TypingSelfTest.TargetHkl((0, Prof(new IntPtr(0x00010409), SwitchInterop.ClsidAvro)), scanned, 0x0845));
        Assert.Equal(scanned,
            TypingSelfTest.TargetHkl((0, Prof(IntPtr.Zero, SwitchInterop.ClsidAvro)), scanned, 0x0845));
        // Not Avro's profile (foreign CLSID or a failed read) is never trusted.
        Assert.Equal(scanned,
            TypingSelfTest.TargetHkl((0, Prof(new IntPtr(0x00020845), Guid.Empty)), scanned, 0x0845));
        Assert.Equal(scanned,
            TypingSelfTest.TargetHkl((-1, Prof(new IntPtr(0x00020845), SwitchInterop.ClsidAvro)), scanned, 0x0845));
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

    // ---- #176: exact TSF profile + focused-child language switch --------

    [Fact]
    public void IsAvroProfile_requires_hr_ok_and_both_avro_guids()
    {
        var avro = new SwitchInterop.InputProfile
        {
            Clsid = SwitchInterop.ClsidAvro,
            GuidProfile = SwitchInterop.ProfileAvro,
            Langid = 0x0845,
        };
        Assert.True(SwitchInterop.IsAvroProfile((0, avro)));
        Assert.False(SwitchInterop.IsAvroProfile((-1, avro))); // unreadable session
        Assert.False(SwitchInterop.IsAvroProfile((0, avro with { Clsid = Guid.Empty })));
        Assert.False(SwitchInterop.IsAvroProfile((0, avro with { GuidProfile = Guid.Empty })));
        // A Bengali langid with a foreign profile is NOT Avro.
        Assert.False(SwitchInterop.IsAvroProfile((0, new SwitchInterop.InputProfile
        {
            Clsid = Guid.NewGuid(),
            GuidProfile = Guid.NewGuid(),
            Langid = 0x0445,
        })));
    }

    [Fact]
    public void LanguageChangeTargets_includes_the_focused_child_when_distinct()
    {
        var top = new IntPtr(100);
        var child = new IntPtr(200);
        Assert.Equal(new[] { top }, SwitchInterop.LanguageChangeTargets(top, IntPtr.Zero));
        Assert.Equal(new[] { top }, SwitchInterop.LanguageChangeTargets(top, top));
        Assert.Equal(new[] { top, child }, SwitchInterop.LanguageChangeTargets(top, child));
    }
}

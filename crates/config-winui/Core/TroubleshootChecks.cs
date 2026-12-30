using System.Diagnostics;

namespace AvroKeyboardConfig.Core;

/// Troubleshoot page checks. Wraps the install-layer probes in Health and adds the
/// runtime rows the old Home page could not see: is the host alive, which
/// text service is active, is the legacy engine competing, is the other
/// locale still enabled. Every row carries an explicit status - an
/// undeterminable state is Unknown, never a fake Ok. This is the SINGLE
/// owner of check rows: the Home page only shows the summary hero.
public static class TroubleshootChecks
{
    public static List<TroubleshootRow> RunAll(string localeTag)
    {
        var probes = Health.RunAll(localeTag);
        var rows = new List<TroubleshootRow>
        {
            FromProbe(probes, Health.Kind.Registration, "registration"),
            FromProbe(probes, Health.Kind.InputList, "input_list"),
            FromProbe(probes, Health.Kind.Dictionary, "dictionary"),
            FromProbe(probes, Health.Kind.UserDict, "user_dict"),
            HostProcess(),
            ActiveService(),
        };
        // Alert-only rows: an absent legacy engine or a clean locale list is
        // nothing to report - a green "not running" row is pure noise.
        foreach (var optional in new[] { OtherLocale(localeTag), LegacyEngine(), HotkeyRow(), VersionSkewRow() })
            if (optional is not null)
                rows.Add(optional);
        // Clear communication: a row that is not Ok carries what to do next,
        // not only what is wrong.
        return rows
            .Select(r => r with
            {
                Detail = NextStep(r.Key, r.Status) is { } next ? $"{r.Detail} {next}" : r.Detail,
                // A row can carry its own verb (the active row knows the mode).
                ActionLabel = r.ActionLabel ?? ActionFor(r.Key, r.Status),
            })
            .ToList();
    }

    /// The next step for a failing/warning row - empty for Ok/Unknown (an
    /// Unknown already explains why it could not determine the state).
    public static string? NextStep(string key, Health.Status status) =>
        status is Health.Status.Fail or Health.Status.Warn
            ? key switch
            {
                "registration" => Strings.S("troubleshoot_next_registration"),
                "input_list" => Strings.S("troubleshoot_next_input_list"),
                "dictionary" => Strings.S("troubleshoot_next_dictionary"),
                "user_dict" => Strings.S("troubleshoot_next_user_dict"),
                "host" => Strings.S("troubleshoot_next_host"),
                _ => null,
            }
            : null;

    /// Selected by Kind, never by position - reordering Health.RunAll must not
    /// silently relabel the rows. A missing probe is an Unknown row, never a
    /// crash in the settings UI (First would throw).
    static TroubleshootRow FromProbe(List<Health.Probe> probes, Health.Kind kind, string key)
    {
        // Localized title: Health's probe titles are English-only literals,
        // which would sit next to the Bangla UI strings.
        var title = Strings.S($"troubleshoot_row_{key}");
        var p = probes.FirstOrDefault(x => x.Kind == kind);
        return p is null
            ? new TroubleshootRow(key, title, Health.Status.Unknown, Strings.S("troubleshoot_probe_missing"))
            : new TroubleshootRow(key, title, p.Status, p.Detail);
    }

    /// The repair verb for a row, mirroring the old Home actions.
    public static string? ActionFor(string key, Health.Status status) => (key, status) switch
    {
        ("registration", Health.Status.Fail) => Strings.S("btn_copy_fix"),
        ("input_list", Health.Status.Fail) => Strings.S("btn_repair"),
        ("dictionary", Health.Status.Ok) => Strings.S("btn_open"),
        ("user_dict", Health.Status.Fail) => Strings.S("btn_open_folder"),
        ("host", Health.Status.Fail) => Strings.S("btn_start_host"),
        ("legacy", Health.Status.Warn) => Strings.S("btn_close_legacy"),
        ("other_locale", Health.Status.Warn) => Strings.S("btn_repair"),
        ("hotkey", Health.Status.Fail) => Strings.S("btn_change_key"),
        ("version", Health.Status.Warn) => Strings.S("btn_restart_host"),
        _ => null,
    };

    // ---- pure helpers (pinned by Tests/TroubleshootTests.cs) -----------------------

    /// The locale tag that is NOT selected. Trims first and defaults to bn-BD
    /// for anything unknown - the Rust twin (input_list.rs::other_tag) guards
    /// against whitespace-poisoned tags the same way.
    public static string OtherTag(string? localeTag) =>
        localeTag?.Trim() == "bn-BD" ? "bn-IN" : "bn-BD";

    /// Twin of tsf/active.rs::langid_is_bangla: a Bengali primary langid
    /// (0x0845 bn-BD, 0x0445 bn-IN) means the Bangla TIP is the active input.
    public static bool IsBanglaLangid(ushort langid) => (langid & 0xFF) == 0x45;

    /// Verdict for the typing self-test: Pass only when the expected Bangla
    /// word appears in the read-back.
    public static Health.Status TypingVerdict(string readBack, string expected) =>
        readBack.Contains(expected, StringComparison.Ordinal)
            ? Health.Status.Ok
            : Health.Status.Fail;

    /// One line per row for the clipboard report.
    public static string Report(IEnumerable<TroubleshootRow> rows) =>
        string.Join(Environment.NewLine,
            rows.Select(r => $"[{r.Status}] {r.Title}: {r.Detail}"));

    // ---- live rows ------------------------------------------------------------

    /// Alert-only (null when clean): the other locale still enabled would
    /// show Avro twice in Win+Space.
    static TroubleshootRow? OtherLocale(string localeTag)
    {
        var other = OtherTag(localeTag);
        using var key = Microsoft.Win32.Registry.CurrentUser.OpenSubKey(
            $@"Control Panel\International\User Profile\{other}");
        var enabled = key?.GetValue(TipInterop.BanglaTipString(other)) is int v && v == 1;
        return enabled
            ? new TroubleshootRow("other_locale", Strings.S("troubleshoot_row_other"), Health.Status.Warn,
                string.Format(Strings.S("troubleshoot_other_present_fmt"), other))
            : null;
    }

    /// Liveness comes from the host's single-instance mutex (the canonical
    /// signal, HostStatus.HostRunning); the process scan only names pids.
    static TroubleshootRow HostProcess()
    {
        var procs = Process.GetProcessesByName("AvroKeyboardHost");
        var pids = string.Join(", ", procs.Select(p => p.Id));
        foreach (var p in procs) p.Dispose();
        return HostStatus.HostRunning()
            ? new TroubleshootRow("host", Strings.S("troubleshoot_row_host"), Health.Status.Ok,
                string.Format(Strings.S("troubleshoot_host_running_fmt"), $"pid {pids}"))
            : new TroubleshootRow("host", Strings.S("troubleshoot_row_host"), Health.Status.Fail,
                Strings.S("troubleshoot_host_missing"));
    }

    /// The session's active keyboard input via TSF GetActiveProfile - real
    /// cross-app truth (the row used to read this app's own foreground HKL
    /// and could never say Ok). The typing self-test remains the row that
    /// answers "can I type right now"; this one names who has the input.
    static TroubleshootRow ActiveService()
    {
        try
        {
            return ActiveRow(SwitchInterop.ActiveProfile());
        }
        catch (Exception ex)
        {
            // A probe must never take the page down: TSF can be absent
            // (fresh install, service restarting) and ActiveProfile then
            // throws instead of returning an hr. Report it as Unknown.
            DebugLog.Append($"ActiveService threw: {ex.Message}", "troubleshoot");
            return new TroubleshootRow("active", Strings.S("troubleshoot_row_active"),
                Health.Status.Unknown, Strings.S("troubleshoot_active_query_failed"));
        }
    }

    /// Pure mapper (pinned by tests): never a fake green and never a Warn on
    /// a healthy English default.
    public static TroubleshootRow ActiveRow((int Hr, SwitchInterop.InputProfile P) r)
    {
        var title = Strings.S("troubleshoot_row_active");
        // S_FALSE (1) = "no active profile" from GetActiveProfile - a valid
        // answer meaning the default English layout, not a query failure.
        if (r.Hr == 1)
            return new TroubleshootRow("active", title, Health.Status.Ok, Strings.S("troubleshoot_active_none"));
        if (r.Hr != 0)
            return new TroubleshootRow("active", title, Health.Status.Unknown,
                Strings.S("troubleshoot_active_query_failed"));
        if (r.P.Clsid == SwitchInterop.ClsidAvro)
        {
            var bangla = IsBanglaLangid(r.P.Langid);
            return new TroubleshootRow("active", title, Health.Status.Ok,
                bangla ? Strings.S("troubleshoot_active_bangla") : Strings.S("troubleshoot_active_english"),
                // The one useful verb: Avro is selected in English mode.
                bangla ? null : Strings.S("btn_switch_bangla"));
        }
        if (IsBanglaLangid(r.P.Langid))
            return new TroubleshootRow("active", title, Health.Status.Warn,
                Strings.S("troubleshoot_active_competitor"));
        return new TroubleshootRow("active", title, Health.Status.Ok,
            Strings.S("troubleshoot_active_none"));
    }

    /// Alert-only (null when absent): a running legacy engine steals keys.
    static TroubleshootRow? LegacyEngine()
    {
        var procs = Process.GetProcessesByName("AvroKeyboard");
        foreach (var p in procs) p.Dispose();
        return procs.Length > 0
            ? new TroubleshootRow("legacy", Strings.S("troubleshoot_row_legacy"), Health.Status.Warn,
                Strings.S("troubleshoot_legacy_running"))
            : null;
    }

    /// Alert-only: the Ctrl+F12 mode switch failed to register (another app
    /// owns the combo). Liveness-gated - a killed host leaves a stale value,
    /// so it is trusted only while the host holds its mutex.
    static TroubleshootRow? HotkeyRow()
    {
        if (!HostStatus.HostRunning())
            return null;
        return HotkeyConflict(HostStatus.PublishedHotkeyStatus())
            ? new TroubleshootRow("hotkey", Strings.S("troubleshoot_row_hotkey"), Health.Status.Fail,
                Strings.S("troubleshoot_hotkey_conflict"))
            : null;
    }

    /// Pure: the published status is "{vk}|{mods}|{ok}|{settings_version}"
    /// (decimal, ok 1/0); ok=0 means the registration failed. Anything
    /// unparsable is no evidence of a problem.
    public static bool HotkeyConflict(string? published)
    {
        var parts = published?.Split('|');
        return parts is { Length: 4 } && parts[2] == "0";
    }

    /// Alert-only: the running host is an older build than the installed exe
    /// (an update installed while the old host kept running). Restarting the
    /// host loads the new one.
    static TroubleshootRow? VersionSkewRow()
    {
        if (!HostStatus.HostRunning())
            return null;
        var published = HostStatus.PublishedHostVersion();
        var dir = Path.GetDirectoryName(Health.TipDllPath(AppContext.BaseDirectory));
        var exe = dir is null ? null : Path.Combine(dir, "AvroKeyboardHost.exe");
        string? installed = null;
        try
        {
            if (exe is not null && File.Exists(exe))
                installed = FileVersionInfo.GetVersionInfo(exe).ProductVersion;
        }
        catch (Exception)
        {
            // unreadable PE metadata: no evidence either
        }
        return VersionSkew(published, installed)
            ? new TroubleshootRow("version", Strings.S("troubleshoot_row_version"),
                Health.Status.Warn,
                string.Format(Strings.S("troubleshoot_version_skew_fmt"), published, installed),
                Strings.S("btn_restart_host"))
            : null;
    }

    /// Pure: skew only when BOTH versions are known and differ (trimmed,
    /// ordinal - the published value is the full semver string).
    public static bool VersionSkew(string? published, string? installed) =>
        !string.IsNullOrWhiteSpace(published)
        && !string.IsNullOrWhiteSpace(installed)
        && !string.Equals(published!.Trim(), installed!.Trim(), StringComparison.Ordinal);
}

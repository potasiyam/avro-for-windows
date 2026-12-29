using System.Diagnostics;

namespace AvroKeyboardConfig.Core;

/// Doctor page checks. Wraps the install-layer probes in Health and adds the
/// runtime rows the old Home page could not see: is the host alive, which
/// text service is active, is the legacy engine competing, is the other
/// locale still enabled. Every row carries an explicit status - an
/// undeterminable state is Unknown, never a fake Ok. This is the SINGLE
/// owner of check rows: the Home page only shows the summary hero.
public static class DoctorChecks
{
    public static List<DoctorRow> RunAll(string localeTag)
    {
        var probes = Health.RunAll(localeTag);
        var rows = new List<DoctorRow>
        {
            FromProbe(probes, Health.Kind.Registration, "registration"),
            FromProbe(probes, Health.Kind.InputList, "input_list"),
            FromProbe(probes, Health.Kind.Dictionary, "dictionary"),
            FromProbe(probes, Health.Kind.UserDict, "user_dict"),
            OtherLocale(localeTag),
            HostProcess(),
            ActiveService(),
            LegacyEngine(),
        };
        return rows.Select(r => r with { ActionLabel = ActionFor(r.Key, r.Status) }).ToList();
    }

    /// Selected by Kind, never by position - reordering Health.RunAll must not
    /// silently relabel the rows.
    static DoctorRow FromProbe(List<Health.Probe> probes, Health.Kind kind, string key)
    {
        var p = probes.First(x => x.Kind == kind);
        // Localized title: Health's probe titles are English-only literals,
        // which would sit next to the Bangla UI strings.
        return new DoctorRow(key, Strings.S($"doctor_row_{key}"), p.Status, p.Detail);
    }

    /// The repair verb for a row, mirroring the old Home actions.
    public static string? ActionFor(string key, Health.Status status) => (key, status) switch
    {
        ("registration", Health.Status.Fail) => Strings.S("btn_copy_fix"),
        ("input_list", Health.Status.Fail) => Strings.S("btn_repair"),
        ("dictionary", Health.Status.Ok) => Strings.S("btn_open"),
        _ => null,
    };

    // ---- pure helpers (pinned by Tests/DoctorTests.cs) -----------------------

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
    public static string Report(IEnumerable<DoctorRow> rows) =>
        string.Join(Environment.NewLine,
            rows.Select(r => $"[{r.Status}] {r.Title}: {r.Detail}"));

    // ---- live rows ------------------------------------------------------------

    static DoctorRow OtherLocale(string localeTag)
    {
        var other = OtherTag(localeTag);
        using var key = Microsoft.Win32.Registry.CurrentUser.OpenSubKey(
            $@"Control Panel\International\User Profile\{other}");
        var enabled = key?.GetValue(TipInterop.BanglaTipString(other)) is int v && v == 1;
        return enabled
            ? new DoctorRow("other_locale", Strings.S("doctor_row_other"), Health.Status.Warn,
                string.Format(Strings.S("doctor_other_present_fmt"), other))
            : new DoctorRow("other_locale", Strings.S("doctor_row_other"), Health.Status.Ok,
                Strings.S("doctor_other_absent"));
    }

    /// Liveness comes from the host's single-instance mutex (the canonical
    /// signal, HostStatus.HostRunning); the process scan only names pids.
    static DoctorRow HostProcess()
    {
        var procs = Process.GetProcessesByName("AvroKeyboardHost");
        var pids = string.Join(", ", procs.Select(p => p.Id));
        foreach (var p in procs) p.Dispose();
        return HostStatus.HostRunning()
            ? new DoctorRow("host", Strings.S("doctor_row_host"), Health.Status.Ok,
                string.Format(Strings.S("doctor_host_running_fmt"), $"pid {pids}"))
            : new DoctorRow("host", Strings.S("doctor_row_host"), Health.Status.Fail,
                Strings.S("doctor_host_missing"));
    }

    /// Foreground thread's keyboard layout - read via its thread id, because
    /// GetKeyboardLayout(0) on this UI thread would only describe the
    /// settings app itself. The Bangla/English mode comes from the persisted
    /// tray mirror.
    static DoctorRow ActiveService()
    {
        var title = Strings.S("doctor_row_active");
        var fg = GetForegroundWindow();
        if (fg == IntPtr.Zero)
            return new DoctorRow("active", title, Health.Status.Unknown, Strings.S("doctor_active_none"));
        var tid = GetWindowThreadProcessId(fg, out _);
        var langid = (ushort)((long)GetKeyboardLayout(tid) & 0xFFFF);
        if (!IsBanglaLangid(langid))
            return new DoctorRow("active", title, Health.Status.Unknown, Strings.S("doctor_active_none"));
        return Persist.ModeOpenOrBangla()
            ? new DoctorRow("active", title, Health.Status.Ok, Strings.S("doctor_active_bangla"))
            : new DoctorRow("active", title, Health.Status.Warn, Strings.S("doctor_active_english"));
    }

    static DoctorRow LegacyEngine()
    {
        var procs = Process.GetProcessesByName("AvroKeyboard");
        foreach (var p in procs) p.Dispose();
        return procs.Length > 0
            ? new DoctorRow("legacy", Strings.S("doctor_row_legacy"), Health.Status.Warn,
                Strings.S("doctor_legacy_running"))
            : new DoctorRow("legacy", Strings.S("doctor_row_legacy"), Health.Status.Ok,
                Strings.S("doctor_legacy_absent"));
    }

    [System.Runtime.InteropServices.DllImport("user32.dll")]
    static extern IntPtr GetForegroundWindow();

    [System.Runtime.InteropServices.DllImport("user32.dll")]
    static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);

    [System.Runtime.InteropServices.DllImport("user32.dll")]
    static extern IntPtr GetKeyboardLayout(uint idThread);
}

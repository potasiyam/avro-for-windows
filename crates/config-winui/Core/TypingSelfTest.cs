using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;

namespace AvroKeyboardConfig.Core;

/// The one check that can actually answer "is Bangla typable?": launch a
/// normal Win32 app (Notepad), put the Bangla TIP on its thread, type real
/// keys and read back what appeared. Any IME that is selected but not
/// composing fails here - the exact class the config page used to miss.
/// Explicitly user-triggered: it opens and closes a scratch Notepad.
public static class TypingSelfTest
{
    public enum Result { Pass, Fail, NotApplicable }

    /// Reason names the NotApplicable cause (no Bangla HKL / app launch /
    /// foreground refused) so the caller can say WHY instead of a blanket
    /// "could not run".
    public sealed record Outcome(Result Result, string ReadBack, string Reason = "");

    /// The probe word and what Avro must produce for it.
    public const string ProbeKeys = "ami";
    public const string Expected = "\u0986\u09AE\u09BF"; // আমি

    public static Outcome Run()
    {
        // English mode is passthrough BY DESIGN - a "fail" here would be a lie.
        if (!Persist.ModeOpenOrBangla())
            return new Outcome(Result.NotApplicable, "", "english_mode");
        var hkl = BanglaHkl();
        if (hkl == IntPtr.Zero)
            return new Outcome(Result.NotApplicable, "", "no_bangla_hkl");
        // #176: activate Avro's exact TSF profile through the same path the
        // app's Switch-to-Bangla button uses. A Bangla *layout* alone can set
        // the langid while a non-Avro TIP (or no TIP) passes Latin keys.
        if (!SwitchInterop.SwitchToBangla())
            return new Outcome(Result.Fail, "", "avro_activate_failed");
        // GetActiveProfile has no thread/document-manager scoping (it reports
        // the session's active profile - TF_IPPMF_FORSESSION belongs to
        // ActivateProfile, not to this read), and
        // crates/config/src/switch.rs::foreground_hkl notes that with per-app
        // input only the foreground thread's HKL is decisive. So the read is
        // NOT a verdict - it only supplies Avro's own layout when it carries
        // one; the thread HKL and the compose read-back decide the outcome.
        var active = SwitchInterop.ActiveProfile();
        // Win11 notepad.exe opens a TAB in the running process, so a fresh
        // pid set would be empty and our keys would land in the user's own
        // document. Diff window HANDLES instead (#143): the probe window is
        // whatever Notepad HWND appeared after launch — including a second
        // window inside a pre-existing process. Cleanup never kills a
        // process that hosted windows before the probe (see CleanupProbe).
        var before = SnapshotWindows();
        var launched = LaunchAndFindNotepad(before);
        if (launched.Hwnd == IntPtr.Zero)
            return new Outcome(Result.NotApplicable, "", launched.Reason.Length > 0 ? launched.Reason : "no_notepad");
        var hwnd = launched.Hwnd;
        try
        {
            var tid = GetWindowThreadProcessId(hwnd, out _);
            var targetHkl = TargetHkl(active, hkl, (long)hkl & 0xFFFF);
            var wantedLangid = (long)targetHkl & 0xFFFF;
            var hklReady = false;
            // Mirror the app's switch path (#176): post WM_INPUTLANGCHANGEREQUEST
            // to the top-level frame AND the focused edit child. The profile read
            // above only picks the posted layout; this loop can only compare the
            // thread's LANGID (an HKL read has no finer identity), so a
            // same-langid foreign layout still satisfies it - the compose
            // read-back is what catches that.
            for (var attempt = 0; attempt < 3; attempt++)
            {
                if (!SwitchInterop.PostInputLangChangeToFocused(hwnd, targetHkl))
                    return new Outcome(Result.NotApplicable, "", "post_refused");
                if (WaitUntil(() => ((long)GetKeyboardLayout(tid) & 0xFFFF) == wantedLangid, 2500))
                {
                    hklReady = true;
                    break;
                }
                SwitchInterop.SwitchToBangla();
            }
            if (!hklReady)
                return new Outcome(Result.NotApplicable, "", "hkl_not_taken");
            SetForegroundWindow(hwnd);
            Thread.Sleep(250);
            // SetForegroundWindow can be refused (another app owns the focus);
            // refuse the probe instead of sending AMI to the wrong window.
            if (GetForegroundWindow() != hwnd)
                return new Outcome(Result.NotApplicable, "", "foreground_refused");
            foreach (var ch in ProbeKeys.ToUpperInvariant())
            {
                // Focus can move mid-probe (notification, Alt+Tab) - re-check
                // before EVERY key so AMI never lands in someone else's doc.
                if (GetForegroundWindow() != hwnd)
                    return new Outcome(Result.NotApplicable, "", "foreground_refused");
                SendKey((ushort)ch);
            }
            // Space commits the composition - the title shows committed text.
            SendKey(0x20);
            var readBack = WaitForReadBack(hwnd, 5000);
            var passed = TroubleshootChecks.TypingVerdict(readBack, Expected) == Health.Status.Ok;
            return new Outcome(
                passed ? Result.Pass : Result.Fail,
                readBack,
                passed ? "" : "tip_not_composing");
        }
        finally
        {
            CleanupProbe(launched, hwnd);
        }
    }

    /// Pure: the HKL to post - Avro's own layout when the active profile is
    /// Avro's and its layout speaks the langid we scanned for, else the first
    /// Bangla-langid layout found (the scan can return a foreign Bengali
    /// keyboard, so the profile only wins when it is Avro's and same-langid).
    public static IntPtr TargetHkl(
        (int Hr, SwitchInterop.InputProfile Profile) active, IntPtr banglaHkl, long wantedLangid) =>
        SwitchInterop.IsAvroProfile(active)
        && active.Profile.Hkl != IntPtr.Zero
        && ((long)active.Profile.Hkl & 0xFFFF) == wantedLangid
            ? active.Profile.Hkl
            : banglaHkl;

    /// #143 cleanup: kill only pids the probe started; when the probe window
    /// lives in a PRE-EXISTING process (Win11 tab / second window), empty the
    /// scratch doc while the probe is still foreground and WM_CLOSE just that
    /// HWND — never Kill() a process hosting the user's own tabs.
    static void CleanupProbe(LaunchResult launched, IntPtr probeHwnd)
    {
        foreach (var pid in launched.StartedPids)
        {
            try
            {
                using var p = Process.GetProcessById(pid);
                p.Kill();
            }
            catch { /* already gone */ }
        }
        if (!launched.ProcessWasPreExisting || probeHwnd == IntPtr.Zero)
            return;
        try
        {
            // Empty the scratch doc so WM_CLOSE stays silent (no save prompt).
            SetForegroundWindow(probeHwnd);
            Thread.Sleep(150);
            if (GetForegroundWindow() != probeHwnd) return; // never close blind
            Chord(0x11, 0x41);    // Ctrl+A: one SendInput, Ctrl still held while A lands
            Tap(0x2E);            // Delete
            Thread.Sleep(150);
            // Re-check: the window may have closed (user, crash) while we typed.
            if (IsWindow(probeHwnd))
                PostMessage(probeHwnd, 0x0010, IntPtr.Zero, IntPtr.Zero); // WM_CLOSE
        }
        catch { /* best-effort: leave the scratch doc open rather than guess */ }
    }

    static void Tap(ushort vk) => Send(ChordPlan([vk]));

    /// A modifier CHORD must go down as one sequence: two Taps release Ctrl
    /// before A is even sent, so "Ctrl+A" degrades to a plain A typed into
    /// the scratch doc.
    static void Chord(params ushort[] vks) => Send(ChordPlan(vks));

    /// Pure seam for tests: a chord's key sequence - every key DOWN in order,
    /// then every key UP in reverse - sent in ONE SendInput batch.
    public static IReadOnlyList<(ushort Vk, bool KeyUp)> ChordPlan(IReadOnlyList<ushort> vks) =>
        vks.Select(v => (v, false)).Concat(vks.Reverse().Select(v => (v, true))).ToList();

    static void Send(IReadOnlyList<(ushort Vk, bool KeyUp)> plan)
    {
        var inputs = plan.Select(k => new INPUT
        {
            type = INPUT_KEYBOARD,
            ki = new KEYBDINPUT { wVk = k.Vk, dwFlags = k.KeyUp ? KEYEVENTF_KEYUP : 0 },
        }).ToArray();
        SendInput((uint)inputs.Length, inputs, Marshal.SizeOf<INPUT>());
        Thread.Sleep(60);
    }

    /// Notepad shows the first line in its title ("*ami - Notepad"), so the
    /// title is the read-back. Pure - pinned by Tests/TroubleshootTests.cs.
    public static string TitleAfterProbe(string title)
    {
        var idx = title.LastIndexOf(" - ", StringComparison.Ordinal);
        var head = idx > 0 ? title[..idx] : title;
        return head.TrimStart('*').Trim();
    }

    static string WaitForReadBack(IntPtr hwnd, int timeoutMs)
    {
        var last = "";
        WaitUntil(() =>
        {
            var t = TitleAfterProbe(Title(hwnd));
            if (t.Length > 0) last = t;
            return t.Contains(Expected, StringComparison.Ordinal);
        }, timeoutMs);
        return last;
    }

    static bool WaitUntil(Func<bool> condition, int timeoutMs)
    {
        var sw = Stopwatch.StartNew();
        while (sw.ElapsedMilliseconds < timeoutMs)
        {
            if (condition()) return true;
            Thread.Sleep(120);
        }
        return condition();
    }

    // ---- interop --------------------------------------------------------------

    static IntPtr BanglaHkl()
    {
        // Only the SELECTED locale's langid - a leftover bn-IN or a foreign
        // Bengali keyboard must never win the scan. (Langid alone still can't
        // prove the HKL is Avro's profile; the compose verdict catches that.)
        var wanted = SwitchInterop.BanglaLangidFor(Persist.LoadLocaleTag());
        foreach (var hkl in SwitchInterop.LoadedLayouts())
            if (((long)hkl & 0xFFFF) == wanted)
                return hkl;
        return IntPtr.Zero;
    }

    /// A visible top-level window snapshot entry (one per HWND).
    public sealed record WindowInfo(int Pid, string Title, string ClassName);

    /// The probe's target plus everything cleanup needs to stay safe (#143):
    /// pids THIS launch started are killed; a window hosted by a pre-existing
    /// process is WM_CLOSED after emptying instead — never Kill() a process
    /// that hosted windows before the probe.
    public sealed record LaunchResult(
        IntPtr Hwnd,
        IReadOnlyCollection<int> StartedPids,
        bool ProcessWasPreExisting,
        string Reason);

    static Dictionary<long, WindowInfo> SnapshotWindows()
    {
        var map = new Dictionary<long, WindowInfo>();
        EnumWindows((h, _) =>
        {
            if (!IsWindowVisible(h)) return true;
            GetWindowThreadProcessId(h, out var pid);
            map[h.ToInt64()] = new WindowInfo((int)pid, Title(h), ClassName(h));
            return true;
        }, IntPtr.Zero);
        return map;
    }

    static string ClassName(IntPtr h)
    {
        var sb = new StringBuilder(512);
        GetClassName(h, sb, 512);
        return sb.ToString();
    }

    static bool LooksLikeNotepad(WindowInfo w) =>
        w.Title.Contains("Notepad", StringComparison.OrdinalIgnoreCase)
        || w.ClassName.Contains("Notepad", StringComparison.OrdinalIgnoreCase);

    /// Pure #143 seam: pick the probe window + cleanup facts from before/after
    /// window snapshots plus the notepad.exe pid sets taken before the launch
    /// and at snapshot time. A new Notepad-titled HWND wins; a pid known before
    /// launch (name snapshot — Win11 session restore keeps notepad running with
    /// zero windows) or visible before marks the host process pre-existing, so
    /// cleanup never kills it. Title/class matching is not language-neutral
    /// on localized Windows ("Bloc de notas") - pid matching is, so a window
    /// on a pid that is a notepad process NOW still counts.
    public static LaunchResult SelectProbeWindow(
        Dictionary<long, WindowInfo> before,
        Dictionary<long, WindowInfo> after,
        IReadOnlySet<int> notepadPidsBefore,
        IReadOnlySet<int> notepadPidsNow)
    {
        bool IsNotepadWindow(WindowInfo w) =>
            LooksLikeNotepad(w) || notepadPidsBefore.Contains(w.Pid) || notepadPidsNow.Contains(w.Pid);

        // Two passes: a window whose pid NEITHER snapshot knew is unambiguously
        // the probe's own; a window on a pre-existing pid (Win11 tab / session
        // restore) may be the user's own document, so it is only taken when
        // nothing fresh appeared.
        foreach (var wantPreExisting in new[] { false, true })
        {
            foreach (var (handle, info) in after)
            {
                if (before.ContainsKey(handle)) continue;              // pre-existing HWND
                if (!IsNotepadWindow(info)) continue;                  // probe window only
                var pid = info.Pid;
                var processWasPreExisting =
                    notepadPidsBefore.Contains(pid) || before.Values.Any(w => w.Pid == pid);
                if (processWasPreExisting != wantPreExisting) continue;
                // Cleanup pids come from the NAME snapshot, not visible windows:
                // a process the probe started may have no visible window yet (or
                // at all) and still must be killed.
                IReadOnlyCollection<int> startedPids = processWasPreExisting
                    ? []
                    : notepadPidsNow.Except(notepadPidsBefore).Order().ToList();
                return new LaunchResult(new IntPtr(handle), startedPids, processWasPreExisting, "");
            }
        }
        return new LaunchResult(IntPtr.Zero, [], false, "no_notepad");
    }

    /// Every running notepad.exe pid, captured BEFORE the probe launches.
    /// Win11 notepad.exe keeps running with zero windows (session restore);
    /// a launch can reuse that hidden pid, and only this name-based snapshot
    /// - not the visible-window diff - can tell "pre-existing" from "ours".
    static HashSet<int> NotepadPids()
    {
        var pids = new HashSet<int>();
        // Win11 Notepad ships as the Store app (Notepad.exe) - GetProcessesByName
        // matches case-insensitively, and the OS filters by name for us.
        foreach (var p in Process.GetProcessesByName("notepad"))
        {
            try { pids.Add(p.Id); }
            catch { /* exited / access denied mid-read */ }
            finally { p.Dispose(); }
        }
        return pids;
    }

    static LaunchResult LaunchAndFindNotepad(Dictionary<long, WindowInfo> before)
    {
        var notepadPidsBefore = NotepadPids();
        try { Process.Start("notepad.exe"); } catch { return new LaunchResult(IntPtr.Zero, [], false, "app_launch"); }
        for (var i = 0; i < 40; i++)
        {
            Thread.Sleep(250);
            var after = SnapshotWindows();
            var picked = SelectProbeWindow(before, after, notepadPidsBefore, NotepadPids());
            if (picked.Hwnd != IntPtr.Zero) return picked;
        }
        return new LaunchResult(IntPtr.Zero, [], false, "no_notepad");
    }

    static string Title(IntPtr h)
    {
        var sb = new StringBuilder(512);
        GetWindowText(h, sb, 512);
        return sb.ToString();
    }

    // ---- SendInput (keybd_event is superseded) --------------------------------

    [StructLayout(LayoutKind.Sequential)]
    struct KEYBDINPUT
    {
        public ushort wVk;
        public ushort wScan;
        public uint dwFlags;
        public uint time;
        public IntPtr dwExtraInfo;
    }

    [StructLayout(LayoutKind.Explicit)]
    struct INPUT
    {
        [FieldOffset(0)] public uint type;
        [FieldOffset(8)] public KEYBDINPUT ki;
    }

    const uint INPUT_KEYBOARD = 1;
    const uint KEYEVENTF_KEYUP = 2;

    static void SendKey(ushort vk)
    {
        var down = new INPUT
        {
            type = INPUT_KEYBOARD,
            ki = new KEYBDINPUT { wVk = vk },
        };
        var up = new INPUT
        {
            type = INPUT_KEYBOARD,
            ki = new KEYBDINPUT { wVk = vk, dwFlags = KEYEVENTF_KEYUP },
        };
        var inputs = new[] { down, up };
        SendInput((uint)inputs.Length, inputs, Marshal.SizeOf<INPUT>());
        Thread.Sleep(80);
    }

    [DllImport("user32.dll", SetLastError = true)]
    static extern uint SendInput(uint n, INPUT[] inputs, int size);

    [DllImport("user32.dll")]
    static extern IntPtr GetKeyboardLayout(uint idThread);

    [DllImport("user32.dll")]
    static extern bool SetForegroundWindow(IntPtr h);

    [DllImport("user32.dll")]
    static extern IntPtr GetForegroundWindow();

    public delegate bool EnumProc(IntPtr h, IntPtr p);

    [DllImport("user32.dll")]
    static extern bool EnumWindows(EnumProc f, IntPtr p);

    [DllImport("user32.dll")]
    static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);

    [DllImport("user32.dll")]
    static extern bool IsWindowVisible(IntPtr h);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern int GetWindowText(IntPtr h, StringBuilder s, int n);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern int GetClassName(IntPtr h, StringBuilder s, int n);

    [DllImport("user32.dll")]
    static extern bool PostMessage(IntPtr h, uint msg, IntPtr w, IntPtr p);

    [DllImport("user32.dll")]
    static extern bool IsWindow(IntPtr h);
}

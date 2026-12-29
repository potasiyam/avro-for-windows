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
        // Win11 notepad.exe opens a TAB in the running process, so a fresh
        // pid set would be empty and our keys would land in the user's own
        // document. Refuse instead of guessing.
        if (NotepadPids().Count > 0)
            return new Outcome(Result.NotApplicable, "", "notepad_running");
        var (hwnd, pids) = LaunchAndFindNotepad();
        if (hwnd == IntPtr.Zero)
            return new Outcome(Result.NotApplicable, "", "no_notepad");
        try
        {
            if (!SwitchInterop.PostInputLangChange(hwnd, hkl))
                return new Outcome(Result.NotApplicable, "", "post_refused");
            // Poll the thread's HKL instead of a fixed sleep: the TIP announce
            // can lag far past any hardcoded budget on a slow machine.
            var tid = GetWindowThreadProcessId(hwnd, out _);
            if (!WaitUntil(() => ((long)GetKeyboardLayout(tid) & 0xFFFF) == ((long)hkl & 0xFFFF), 4000))
                return new Outcome(Result.NotApplicable, "", "hkl_not_taken");
            SetForegroundWindow(hwnd);
            Thread.Sleep(250);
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
            return new Outcome(
                TroubleshootChecks.TypingVerdict(readBack, Expected) == Health.Status.Ok
                    ? Result.Pass
                    : Result.Fail,
                readBack);
        }
        finally
        {
            // Kill the instances WE started - never WM_CLOSE, which pops the
            // save prompt for a dirty scratch doc. The fresh pid set matters:
            // Win11 notepad.exe is an app-exec alias and the launched process
            // can be a stub that exits at once.
            foreach (var pid in pids)
            {
                try
                {
                    using var p = Process.GetProcessById(pid);
                    p.Kill();
                }
                catch { /* already gone */ }
            }
        }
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

    static (IntPtr Hwnd, HashSet<int> Pids) LaunchAndFindNotepad()
    {
        var before = NotepadPids();
        try { Process.Start("notepad.exe"); } catch { return (IntPtr.Zero, []); }
        for (var i = 0; i < 40; i++)
        {
            Thread.Sleep(250);
            var fresh = NotepadPids().Except(before).ToHashSet();
            if (fresh.Count == 0) continue;
            var hwnd = TopWindowOf(fresh);
            if (hwnd != IntPtr.Zero) return (hwnd, fresh);
        }
        return (IntPtr.Zero, []);
    }

    static HashSet<int> NotepadPids() =>
        Process.GetProcessesByName("notepad").Select(p => { var id = p.Id; p.Dispose(); return id; }).ToHashSet();

    static IntPtr TopWindowOf(HashSet<int> pids)
    {
        var found = IntPtr.Zero;
        EnumWindows((h, _) =>
        {
            if (!IsWindowVisible(h)) return true;
            GetWindowThreadProcessId(h, out var pid);
            if (!pids.Contains((int)pid)) return true;
            found = h;
            return false;
        }, IntPtr.Zero);
        return found;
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
}

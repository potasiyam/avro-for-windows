using System.Runtime.InteropServices;

namespace AvroKeyboardConfig.Core;

/// Mirror of crates/config/src/switch.rs — session-wide input switching via
/// TSF's ITfInputProcessorProfileMgr. The vtable order (ActivateProfile is
/// the FIRST slot after IUnknown) and both GUIDs are verified against
/// msctf.h (10.0.26100.0) and windows-0.62.2's generated constants.
///
/// NativeAOT: built-in COM interop ([ComImport] RCWs created via
/// Activator.CreateInstance) is disabled under PublishAot (IL2072 — the old
/// CreateMgr could not run AOT), so the manager is created with a raw
/// ole32!CoCreateInstance and the two needed slots are invoked through
/// verified-index function pointers. Same discipline as the Rust twin's
/// windows-rs bindings; the slot order is load-bearing (a reordered draft
/// segfaulted the host).
public static class SwitchInterop
{
    public static readonly Guid ClsidAvro = new("48E0917F-240B-4786-B6DF-9C20736E73E8");
    public static readonly Guid ProfileAvro = new("9A808248-44DC-43D6-B384-0005C5626714");
    static readonly Guid ClsidTfInputProcessorProfiles = new("33C53A50-F456-4884-B049-85FD643ECFED");
    /// ITfInputProcessorProfileMgr IID {71C6E74C-0F28-11D8-A82A-00065B84435C}.
    static readonly Guid IidTfInputProcessorProfileMgr = new("71C6E74C-0F28-11D8-A82A-00065B84435C");
    /// ITfInputProcessorProfiles IID {1F02B6C5-7842-4EE6-8A0B-9A24183A95CA} -
    /// same object, the OLDER interface that owns EnableLanguageProfile.
    static readonly Guid IidTfInputProcessorProfiles = new("1F02B6C5-7842-4EE6-8A0B-9A24183A95CA");

    const uint TfProfileTypeInputProcessor = 1;
    const uint TfProfileTypeKeyboardLayout = 2;
    // FORSESSION = 0x20000000 (msctf.h, verified against 10.0.26100.0).
    // DONTCARECURRENTINPUTLANGUAGE (0x4) is deliberately NOT set — it freezes
    // the focused thread's input.
    const uint TfIppmfForSession = 0x20000000;
    const uint ClsctxInprocServer = 1;
    const uint CoinitApartmentthreaded = 0x2;
    const int SFalse = 1;
    const int RpcEChangedMode = unchecked((int)0x80010106);

    /// ITfInputProcessorProfileMgr vtable indices: [0–2] IUnknown,
    /// [3] ActivateProfile, [4] DeactivateProfile, [5] GetProfile,
    /// [6] EnumProfiles, [7] ReleaseInputProcessor, [8] RegisterProfile,
    /// [9] UnregisterProfile, [10] GetActiveProfile. Slots 4–9 are never
    /// called here but the indices still encode the verified order — NEVER
    /// renumber: a reordered draft segfaulted the host.
    internal const int SlotActivateProfile = 3;
    internal const int SlotGetActiveProfile = 10;
    /// ITfInputProcessorProfiles slot (metadata-verified order: Register,
    /// Unregister, AddLanguageProfile, RemoveLanguageProfile,
    /// EnumInputProcessorInfo, GetDefaultLanguageProfile,
    /// SetDefaultLanguageProfile, ActivateLanguageProfile,
    /// GetActiveLanguageProfile, GetLanguageProfileDescription,
    /// GetCurrentLanguage, ChangeCurrentLanguage, GetLanguageList,
    /// EnumLanguageProfiles, EnableLanguageProfile).
    internal const int SlotEnableLanguageProfile = 17;
    /// ITfInputProcessorProfiles slot 18: IsEnabledLanguageProfile.
    internal const int SlotIsEnabledLanguageProfile = 18;

    /// GUID_TFCAT_TIP_KEYBOARD (msctf.h) - the category GetActiveProfile
    /// reports: the active keyboard input, not a mouse/other TIP category.
    static readonly Guid CatidKeyboard = new("34745C63-B2F0-4784-8B67-5E12C8701A31");

    /// TF_INPUTPROCESSORPROFILE (msctf.h), field order exact:
    /// dwProfileType, langid, clsid, guidProfile, catid, hklSubstitute,
    /// dwCaps, hkl, dwFlags. Sequential layout gives the native padding
    /// (2 bytes after langid, hkl 8-aligned on x64) - 88 bytes total. The
    /// trailing three fields are unused here but REQUIRED: GetActiveProfile
    /// takes no size parameter, so TSF cannot detect a short buffer - it
    /// writes the whole native struct and a shorter one overruns the stack.
    /// Size pinned by Tests/TroubleshootTests.cs::InputProfile_layout_matches_the_native_struct.
    [StructLayout(LayoutKind.Sequential)]
    public struct InputProfile
    {
        public uint ProfileType;
        public ushort Langid;
        public Guid Clsid;
        public Guid GuidProfile;
        public Guid Catid;
        public IntPtr HklSubstitute;
        public uint DwCaps;
        public IntPtr Hkl;
        public uint DwFlags;
    }

    [UnmanagedFunctionPointer(CallingConvention.Winapi)]
    delegate int ActivateProfileFn(IntPtr self, uint dwProfileType, ushort langid,
        IntPtr pClsid, IntPtr pGuidProfile, IntPtr hkl, uint dwFlags);

    [UnmanagedFunctionPointer(CallingConvention.Winapi)]
    delegate int GetActiveProfileFn(IntPtr self, IntPtr pCatid, out InputProfile profile);

    [UnmanagedFunctionPointer(CallingConvention.Winapi)]
    delegate int EnableLanguageProfileFn(IntPtr self, IntPtr pclsid, ushort langid,
        IntPtr pguidProfile, int fEnable);

    [UnmanagedFunctionPointer(CallingConvention.Winapi)]
    delegate int IsEnabledLanguageProfileFn(IntPtr self, IntPtr pclsid, ushort langid,
        IntPtr pguidProfile, out int pfEnable);

    public static ushort BanglaLangid() => BanglaLangidFor(Persist.LoadLocaleTag());

    /// bn-IN profiles are registered under langid 0x0445, bn-BD under 0x0845.
    /// Pure mapping — public for tests (switch.rs::english_langid twin).
    public static ushort BanglaLangidFor(string localeTag) =>
        localeTag == "bn-IN" ? (ushort)0x0445 : (ushort)0x0845;

    /// English-family language id (primary language id 0x09 — US, UK, AU,
    /// CA, ...). Pure predicate — public for tests (switch.rs::english_langid twin).
    public static bool IsEnglishLangid(ushort langid) => (langid & 0x3FF) == 0x09;

    /// First English-family layout among the loaded layouts, so toggle-out
    /// works without a US layout.
    static (IntPtr Hkl, ushort Langid) EnglishLayout()
    {
        foreach (var hkl in LoadedLayouts())
        {
            ushort langid = (ushort)((long)hkl & 0xFFFF);
            if (IsEnglishLangid(langid))
                return (hkl, langid);
        }
        return (IntPtr.Zero, 0);
    }

    public static bool SwitchToBangla()
    {
        try
        {
            IntPtr mgr = CreateMgr();
            try
            {
                unsafe
                {
                    // Locals are stack-fixed for the enclosing scope (the
                    // native call completes before it exits) — no fixed needed.
                    Guid clsid = ClsidAvro, profile = ProfileAvro;
                    int hr = CallActivateProfile(mgr, TfProfileTypeInputProcessor,
                        BanglaLangid(), &clsid, &profile, IntPtr.Zero);
                    Log($"SwitchToBangla: langid=0x{BanglaLangid():X} ActivateProfile hr=0x{hr:X8}");
                    return hr == 0;
                }
            }
            finally
            {
                Marshal.Release(mgr);
            }
        }
        catch (Exception ex)
        {
            Log($"SwitchToBangla: exception {ex.Message}");
            return false;
        }
    }

    public static bool SwitchToEnglish()
    {
        try
        {
            var (hkl, langid) = EnglishLayout();
            Log($"SwitchToEnglish: hkl=0x{hkl.ToInt64():X} langid=0x{langid:X}");
            if (hkl == IntPtr.Zero)
                return false;
            IntPtr mgr = CreateMgr();
            try
            {
                int hr;
                unsafe
                {
                    Guid nil = Guid.Empty;
                    // For a keyboard-layout profile, clsid/guidProfile must
                    // be GUID_NULL (Rust twin: activate_english).
                    hr = CallActivateProfile(mgr, TfProfileTypeKeyboardLayout,
                        langid, &nil, &nil, hkl);
                }
                Log($"SwitchToEnglish: ActivateProfile hr=0x{hr:X8}");
                if (hr != 0)
                    return false;
                // Two-level activation: a thread that typed through the TIP keeps
                // it after the session default moves — ask the foreground window to
                // switch its own thread input (switch.rs::post_language_change).
                PostLanguageChange(hkl);
                return true;
            }
            finally
            {
                Marshal.Release(mgr);
            }
        }
        catch (Exception ex)
        {
            Log($"SwitchToEnglish: exception {ex.Message}");
            return false;
        }
    }

    /// Raw in-proc creation of the TSF profile manager. Returns the interface
    /// pointer; the CALLER releases it (try/finally) — mirrors the Rust
    /// twin's drop semantics where the old RCW relied on finalizers.
    static IntPtr CreateMgr() => CreateCom(IidTfInputProcessorProfileMgr);

    /// Raw in-proc creation of the TSF object for ONE interface id; the
    /// CALLER releases it (try/finally).
    static IntPtr CreateCom(Guid iid)
    {
        InitCom();
        int hr = CoCreateInstance(ClsidTfInputProcessorProfiles, IntPtr.Zero,
            ClsctxInprocServer, iid, out IntPtr obj);
        if (hr != 0)
            Marshal.ThrowExceptionForHR(hr);
        return obj;
    }

    /// The Rust twin's init_com(): apartment-threaded COM for the calling
    /// thread, tolerating S_FALSE (already initialized) and
    /// RPC_E_CHANGED_MODE (thread pinned to another apartment — usable).
    static void InitCom()
    {
        int hr = CoInitializeEx(IntPtr.Zero, CoinitApartmentthreaded);
        if (hr != 0 && hr != SFalse && hr != RpcEChangedMode)
            Marshal.ThrowExceptionForHR(hr);
    }

    /// Slot 3 — ActivateProfile through the verified vtable index.
    static unsafe int CallActivateProfile(IntPtr mgr, uint profileType, ushort langid,
        Guid* pClsid, Guid* pGuidProfile, IntPtr hkl)
    {
        IntPtr vtbl = Marshal.ReadIntPtr(mgr);
        IntPtr slot = Marshal.ReadIntPtr(vtbl, SlotActivateProfile * IntPtr.Size);
        var fn = (ActivateProfileFn)Marshal.GetDelegateForFunctionPointer(
            slot, typeof(ActivateProfileFn));
        return fn(mgr, profileType, langid, (IntPtr)pClsid, (IntPtr)pGuidProfile,
            hkl, TfIppmfForSession);
    }

    /// Slot 10 - GetActiveProfile for the keyboard category. Returns the raw
    /// hr plus the profile; a non-zero hr (e.g. no active profile in odd
    /// session states) is the caller's Unknown, never a silent Ok.
    public static unsafe (int Hr, InputProfile Profile) ActiveProfile()
    {
        IntPtr mgr = IntPtr.Zero;
        try
        {
            mgr = CreateMgr();
            Guid catid = CatidKeyboard;
            IntPtr vtbl = Marshal.ReadIntPtr(mgr);
            IntPtr slot = Marshal.ReadIntPtr(vtbl, SlotGetActiveProfile * IntPtr.Size);
            var fn = (GetActiveProfileFn)Marshal.GetDelegateForFunctionPointer(
                slot, typeof(GetActiveProfileFn));
            int hr = fn(mgr, (IntPtr)(&catid), out InputProfile p);
            Log($"ActiveProfile: hr=0x{hr:X8} langid=0x{p.Langid:X} clsid={p.Clsid}");
            return (hr, p);
        }
        catch (Exception ex)
        {
            Log($"ActiveProfile: exception {ex.Message}");
            return (ex.HResult != 0 ? ex.HResult : unchecked((int)0x80004005), default);
        }
        finally
        {
            // Marshal.Release(0) throws ArgumentNullException('pUnk') and
            // would mask the real answer - release only a live pointer.
            if (mgr != IntPtr.Zero)
                Marshal.Release(mgr);
        }
    }

    /// Pure #176 predicate: the session's active TSF profile is Avro's exact
    /// CLSID + profile GUID, not merely a Bengali layout (any bn-IN/bn-BD HKL
    /// satisfies langid, while a non-Avro TIP still passes Latin keys through).
    internal static bool IsAvroProfile((int Hr, InputProfile Profile) observed) =>
        observed.Hr == 0
        && observed.Profile.Clsid == ClsidAvro
        && observed.Profile.GuidProfile == ProfileAvro;

    /// Enable or disable ONE language profile for this user. This is the
    /// Settings-app API: it updates the persisted list AND the live switcher
    /// (ILOT_UNINSTALL is a silent no-op for input processors; raw registry
    /// edits are ignored by ctfmon's cache). Rust twin:
    /// input_list.rs::tsf_enable_profile, used by disable_tip_for_tag.
    public static unsafe bool SetProfileEnabled(ushort langid, bool enable)
    {
        IntPtr obj = CreateCom(IidTfInputProcessorProfiles);
        try
        {
            IntPtr vtbl = Marshal.ReadIntPtr(obj);
            IntPtr slot = Marshal.ReadIntPtr(vtbl, SlotEnableLanguageProfile * IntPtr.Size);
            var fn = (EnableLanguageProfileFn)Marshal.GetDelegateForFunctionPointer(
                slot, typeof(EnableLanguageProfileFn));
            Guid clsid = ClsidAvro, profile = ProfileAvro;
            int hr = fn(obj, (IntPtr)(&clsid), langid, (IntPtr)(&profile), enable ? 1 : 0);
            Log($"SetProfileEnabled: langid=0x{langid:X} enable={enable} hr=0x{hr:X8}");
            return hr == 0;
        }
        finally
        {
            Marshal.Release(obj);
        }
    }

    /// #177: ask TSF whether Avro's exact profile is enabled for this user
    /// (ITfInputProcessorProfiles::IsEnabledLanguageProfile, slot 18). No write,
    /// no registry round-trip. null = TSF/COM could not answer, so the caller
    /// may fall back to the registry; never treats an error as "disabled".
    internal static unsafe bool? IsProfileEnabled(ushort langid)
    {
        try
        {
            IntPtr obj = CreateCom(IidTfInputProcessorProfiles);
            try
            {
                IntPtr vtbl = Marshal.ReadIntPtr(obj);
                IntPtr slot = Marshal.ReadIntPtr(vtbl, SlotIsEnabledLanguageProfile * IntPtr.Size);
                var fn = (IsEnabledLanguageProfileFn)Marshal.GetDelegateForFunctionPointer(
                    slot, typeof(IsEnabledLanguageProfileFn));
                Guid clsid = ClsidAvro, profile = ProfileAvro;
                int hr = fn(obj, (IntPtr)(&clsid), langid, (IntPtr)(&profile), out int enabled);
                Log($"IsProfileEnabled: langid=0x{langid:X} hr=0x{hr:X8} enabled={enabled}");
                return hr == 0 ? enabled != 0 : null;
            }
            finally
            {
                if (obj != IntPtr.Zero)
                    Marshal.Release(obj);
            }
        }
        catch (Exception ex)
        {
            Log($"IsProfileEnabled: exception {ex.GetType().Name}: {ex.Message}");
            return null;
        }
    }

    /// QA diagnostics for the switch paths (same capped file as App's error
    /// hook - Core/DebugLog.cs, gate #66 criterion 3).
    static void Log(string text) => DebugLog.Append(text, "switch");

    const uint WM_INPUTLANGCHANGEREQUEST = 0x0050;

    static void PostLanguageChange(IntPtr hkl)
    {
        IntPtr fg = GetForegroundWindow();
        if (fg != IntPtr.Zero)
            PostMessageW(fg, WM_INPUTLANGCHANGEREQUEST, UIntPtr.Zero, (IntPtr)(long)hkl);
    }

    /// Every HKL the session has loaded - one source for HKL scans (the
    /// English/Bangla layout pickers and the Troubleshoot's typing probe).
    internal static IntPtr[] LoadedLayouts()
    {
        int count = GetKeyboardLayoutList(0, null);
        if (count <= 0)
            return [];
        var buf = new IntPtr[count];
        GetKeyboardLayoutList(count, buf);
        return buf;
    }

    /// Post WM_INPUTLANGCHANGEREQUEST to ONE window - the language-switch
    /// primitive, shared with the Troubleshoot's typing probe.
    internal static bool PostInputLangChange(IntPtr hwnd, IntPtr hkl) =>
        PostMessageW(hwnd, WM_INPUTLANGCHANGEREQUEST, UIntPtr.Zero, hkl);

    /// Pure #176 seam: the target windows of a language-change request in
    /// order - the top-level frame plus the focused child when different.
    /// Mirrors switch.rs::post_language_change: TSF-managed frames can swallow
    /// the legacy message; only a proc chain reaching DefWindowProc (typically
    /// the focused edit) acts on it, which is why Win11 packaged Notepad could
    /// take the HKL yet keep typing English in the probe.
    internal static IReadOnlyList<IntPtr> LanguageChangeTargets(IntPtr hwnd, IntPtr focused) =>
        focused != IntPtr.Zero && focused != hwnd ? [hwnd, focused] : [hwnd];

    /// Post to the probe's top-level HWND AND its focused child on the same
    /// thread (see LanguageChangeTargets). Returns whether any post succeeded.
    internal static bool PostInputLangChangeToFocused(IntPtr hwnd, IntPtr hkl)
    {
        var tid = GetWindowThreadProcessId(hwnd, out _);
        var gti = new GUITHREADINFO { cbSize = Marshal.SizeOf<GUITHREADINFO>() };
        var focused = tid != 0 && GetGUIThreadInfo(tid, ref gti) ? gti.hwndFocus : IntPtr.Zero;
        var ok = false;
        foreach (var target in LanguageChangeTargets(hwnd, focused))
            ok |= PostInputLangChange(target, hkl);
        return ok;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct GuiRect
    {
        public int Left, Top, Right, Bottom;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct GUITHREADINFO
    {
        public int cbSize;
        public uint flags;
        public IntPtr hwndActive;
        public IntPtr hwndFocus;
        public IntPtr hwndCapture;
        public IntPtr hwndMenuOwner;
        public IntPtr hwndMoveSize;
        public IntPtr hwndCaret;
        public GuiRect rcCaret;
    }

    [DllImport("user32.dll")]
    static extern bool GetGUIThreadInfo(uint idThread, ref GUITHREADINFO lpgui);

    [DllImport("user32.dll")]
    static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint lpdwProcessId);

    [DllImport("ole32.dll")]
    static extern int CoCreateInstance(in Guid rclsid, IntPtr pUnkOuter,
        uint dwClsContext, in Guid riid, out IntPtr ppv);

    [DllImport("ole32.dll")]
    static extern int CoInitializeEx(IntPtr pvReserved, uint dwCoInit);

    [DllImport("user32.dll")]
    static extern int GetKeyboardLayoutList(int nBuff, IntPtr[]? lpList);

    [DllImport("user32.dll")]
    static extern IntPtr GetForegroundWindow();

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    static extern bool PostMessageW(IntPtr hWnd, uint msg, UIntPtr wParam, IntPtr lParam);
}

using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;

namespace AvroKeyboardConfig.Services;

/// <summary>
/// The Win32 prompt used before WinUI exists. When the Windows App SDK runtime
/// is missing, WinUI itself cannot start, so the repair UI must not depend on
/// it: TaskDialogIndirect (Common Controls v6, see app.manifest) with a
/// MessageBox fallback for hosts where the export is unavailable.
/// </summary>
public static class Win32Dialog
{
    public const int ButtonInstall = 101;
    public const int ButtonCopyLink = 102;
    public const int ButtonClose = 103;
    const int CancelButtonId = 2; // IDCANCEL

    /// <summary>Worker outcome "the user dismissed the progress dialog".</summary>
    public const int WorkerCancelled = -2;

    // ---- public API -------------------------------------------------------

    /// <summary>Three-choice prompt: install / copy link / close. Returns one of the button ids.</summary>
    public static int Show(string title, string instruction, string content,
        string installText, string copyText, string closeText)
    {
        var buttons = new[]
        {
            new Button(ButtonInstall, installText),
            new Button(ButtonCopyLink, copyText),
            new Button(ButtonClose, closeText),
        };
        if (TryTaskDialog(title, instruction, content, buttons, ButtonInstall,
                marquee: false, callback: IntPtr.Zero, out int pressed))
            return pressed;

        // Fallback: Yes = install, No = copy link, Cancel = close.
        int box = MessageBoxW(IntPtr.Zero, $"{instruction}\n\n{content}", title,
            MB_YESNOCANCEL | MB_ICONWARNING | MB_SETFOREGROUND);
        return box switch
        {
            IDYES => ButtonInstall,
            IDNO => ButtonCopyLink,
            _ => ButtonClose,
        };
    }

    /// <summary>
    /// Runs <paramref name="work"/> behind a marquee progress dialog (Cancel
    /// button). Returns the worker's value, <see cref="WorkerCancelled"/> when
    /// the user dismissed it, or runs the work inline when TaskDialog is
    /// unavailable.
    /// </summary>
    public static int RunWithProgress(string title, string instruction, string cancelText,
        Func<CancellationToken, int> work)
    {
        _work = work;
        _cts = new CancellationTokenSource();
        _worker = null;
        _workDone = false;
        _workResult = int.MinValue;
        try
        {
            var buttons = new[] { new Button(CancelButtonId, cancelText) };
            unsafe
            {
                if (!TryTaskDialog(title, instruction, "", buttons, CancelButtonId,
                        marquee: true,
                        callback: (IntPtr)(delegate* unmanaged[Stdcall]<IntPtr, uint, IntPtr, IntPtr, IntPtr, int>)&ProgressCallback,
                        out _))
                    return work(CancellationToken.None);
            }

            lock (Gate)
            {
                if (_workDone) return _workResult;
                _cts.Cancel();
            }
            _worker?.Join(TimeSpan.FromSeconds(10));
            return WorkerCancelled;
        }
        finally
        {
            // No Dispose: the worker may still hold the token after a cancel.
            // An unregistered CTS owns nothing worth reclaiming deterministically.
            _work = null;
        }
    }

    /// <summary>Copy text to the clipboard (retries a briefly locked clipboard).</summary>
    public static bool CopyText(string text)
    {
        for (int attempt = 0; attempt < 5; attempt++)
        {
            if (!OpenClipboard(IntPtr.Zero))
            {
                Thread.Sleep(50);
                continue;
            }
            try
            {
                _ = EmptyClipboard();
                IntPtr handle = GlobalAlloc(GMEM_MOVEABLE, (UIntPtr)((text.Length + 1) * sizeof(char)));
                if (handle == IntPtr.Zero) return false;
                IntPtr target = GlobalLock(handle);
                if (target == IntPtr.Zero)
                {
                    _ = GlobalFree(handle);
                    return false;
                }
                try
                {
                    Marshal.Copy(text.ToCharArray(), 0, target, text.Length);
                    Marshal.WriteInt16(target, text.Length * sizeof(char), 0);
                }
                finally
                {
                    _ = GlobalUnlock(handle);
                }
                if (SetClipboardData(CF_UNICODETEXT, handle) == IntPtr.Zero)
                {
                    _ = GlobalFree(handle);
                    return false;
                }
                return true; // the system owns handle now
            }
            finally
            {
                _ = CloseClipboard();
            }
        }
        return false;
    }

    public static void ShowMessage(string title, string text) =>
        _ = MessageBoxW(IntPtr.Zero, text, title, MB_OK | MB_ICONINFORMATION | MB_SETFOREGROUND);

    /// <summary>Last-resort error prompt (unhandled exception fallback).</summary>
    public static void ShowError(string title, string text) =>
        _ = MessageBoxW(IntPtr.Zero, text, title, MB_OK | MB_ICONERROR | MB_SETFOREGROUND);

    // ---- progress worker --------------------------------------------------

    static readonly object Gate = new();
    static Func<CancellationToken, int>? _work;
    static CancellationTokenSource? _cts;
    static Thread? _worker;
    static bool _workDone;
    static int _workResult;

    [UnmanagedCallersOnly(CallConvs = new[] { typeof(CallConvStdcall) })]
    static int ProgressCallback(IntPtr hwnd, uint msg, IntPtr wParam, IntPtr lParam, IntPtr data)
    {
        if (msg != TDN_CREATED) return 0;

        var work = _work!;
        var token = _cts!.Token;
        var thread = new Thread(() =>
        {
            int result;
            try
            {
                result = work(token);
            }
            catch (OperationCanceledException)
            {
                result = WorkerCancelled;
            }
            catch
            {
                result = -1;
            }
            lock (Gate)
            {
                _workResult = result;
                _workDone = true;
            }
            // End the modal dialog from the worker: TDM_CLICK_BUTTON on the
            // Cancel button, which the dialog thread pumps normally. A failure
            // to close it must not take the process down after the work is done:
            // the dialog stays up and the caller's bounded join takes over.
            try
            {
                _ = SendMessage(hwnd, TDM_CLICK_BUTTON, CancelButtonId, IntPtr.Zero);
            }
            catch
            {
                // Nothing to recover: the result is already recorded above.
            }
        })
        { IsBackground = true, Name = "runtime-repair" };
        _worker = thread;
        thread.Start();
        return 0;
    }

    // ---- TaskDialogIndirect interop ---------------------------------------

    const uint TDF_ALLOW_DIALOG_CANCELLATION = 0x0008;
    const uint TDF_SHOW_MARQUEE_PROGRESS_BAR = 0x0400;
    const uint TDF_SIZE_TO_CONTENT = 0x01000000;
    const uint TDM_CLICK_BUTTON = 0x0400 + 102;
    const uint TDN_CREATED = 0;

    const uint MB_OK = 0x0;
    const uint MB_YESNOCANCEL = 0x3;
    const uint MB_ICONERROR = 0x10;
    const uint MB_ICONWARNING = 0x30;
    const uint MB_ICONINFORMATION = 0x40;
    const uint MB_SETFOREGROUND = 0x10000;
    const int IDYES = 6;
    const int IDNO = 7;

    const uint CF_UNICODETEXT = 13;
    const uint GMEM_MOVEABLE = 0x2;

    readonly record struct Button(int Id, string Text);

    [StructLayout(LayoutKind.Sequential)]
    struct NativeButton
    {
        public int Id;
        public IntPtr Text;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct TaskDialogConfig
    {
        public uint cbSize;
        public IntPtr hwndParent;
        public IntPtr hInstance;
        public uint dwFlags;
        public uint dwCommonButtons;
        public IntPtr pszWindowTitle;
        public IntPtr MainIcon; // union: HICON hMainIcon / PCWSTR pszMainIcon
        public IntPtr pszMainInstruction;
        public IntPtr pszContent;
        public uint cButtons;
        public IntPtr pButtons;
        public int nDefaultButton;
        public uint cRadioButtons;
        public IntPtr pRadioButtons;
        public int nDefaultRadioButton;
        public IntPtr pszVerificationText;
        public IntPtr pszExpandedInformation;
        public IntPtr pszExpandedControlText;
        public IntPtr pszCollapsedControlText;
        public IntPtr FooterIcon; // union: HICON hFooterIcon / PCWSTR pszFooterIcon
        public IntPtr pszFooter;
        public IntPtr pfCallback;
        public IntPtr lpCallbackData;
        public uint cxWidth;
    }

    static unsafe bool TryTaskDialog(string title, string instruction, string content,
        Button[] buttons, int defaultButton, bool marquee, IntPtr callback, out int pressed)
    {
        pressed = 0;
        IntPtr titlePtr = Marshal.StringToHGlobalUni(title);
        IntPtr instructionPtr = Marshal.StringToHGlobalUni(instruction);
        IntPtr contentPtr = Marshal.StringToHGlobalUni(content);
        var textPtrs = new IntPtr[buttons.Length];
        try
        {
            for (int i = 0; i < buttons.Length; i++)
                textPtrs[i] = Marshal.StringToHGlobalUni(buttons[i].Text);

            var native = new NativeButton[buttons.Length];
            for (int i = 0; i < buttons.Length; i++)
                native[i] = new NativeButton { Id = buttons[i].Id, Text = textPtrs[i] };

            fixed (NativeButton* buttonsPtr = native)
            {
                var config = new TaskDialogConfig
                {
                    cbSize = (uint)Marshal.SizeOf<TaskDialogConfig>(),
                    dwFlags = TDF_ALLOW_DIALOG_CANCELLATION | TDF_SIZE_TO_CONTENT |
                              (marquee ? TDF_SHOW_MARQUEE_PROGRESS_BAR : 0),
                    pszWindowTitle = titlePtr,
                    MainIcon = (IntPtr)0xFFFF, // TD_WARNING_ICON = MAKEINTRESOURCE(-1)
                    pszMainInstruction = instructionPtr,
                    pszContent = contentPtr,
                    cButtons = (uint)native.Length,
                    pButtons = (IntPtr)buttonsPtr,
                    nDefaultButton = defaultButton,
                    pfCallback = callback,
                };
                int hr = TaskDialogIndirect(ref config, out int button, out _, out _);
                if (hr < 0) return false;
                pressed = button;
                return true;
            }
        }
        catch (EntryPointNotFoundException)
        {
            return false; // comctl32 v5: no TaskDialogIndirect
        }
        catch (DllNotFoundException)
        {
            return false;
        }
        finally
        {
            Marshal.FreeHGlobal(titlePtr);
            Marshal.FreeHGlobal(instructionPtr);
            Marshal.FreeHGlobal(contentPtr);
            foreach (var ptr in textPtrs)
                Marshal.FreeHGlobal(ptr);
        }
    }

    [DllImport("comctl32.dll", ExactSpelling = true)]
    static extern int TaskDialogIndirect(ref TaskDialogConfig config,
        out int button, out int radioButton, out int verificationFlagChecked);

    [DllImport("user32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    static extern int MessageBoxW(IntPtr hwnd, string text, string caption, uint type);

    [DllImport("user32.dll", CharSet = CharSet.Unicode, ExactSpelling = true, EntryPoint = "SendMessageW")]
    static extern IntPtr SendMessage(IntPtr hwnd, uint msg, IntPtr wParam, IntPtr lParam);

    [DllImport("user32.dll", SetLastError = true)]
    static extern bool OpenClipboard(IntPtr owner);

    [DllImport("user32.dll")]
    static extern bool EmptyClipboard();

    [DllImport("user32.dll")]
    static extern IntPtr SetClipboardData(uint format, IntPtr memory);

    [DllImport("user32.dll")]
    static extern bool CloseClipboard();

    [DllImport("kernel32.dll")]
    static extern IntPtr GlobalAlloc(uint flags, UIntPtr bytes);

    [DllImport("kernel32.dll")]
    static extern IntPtr GlobalLock(IntPtr memory);

    [DllImport("kernel32.dll")]
    static extern bool GlobalUnlock(IntPtr memory);

    [DllImport("kernel32.dll")]
    static extern IntPtr GlobalFree(IntPtr memory);
}

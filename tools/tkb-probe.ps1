# tools/tkb-probe.ps1 - Phase A no-hardware touch-keyboard probe (issue #133,
# extended for #188 control & presence).
# Diagnostic: read-only by default, fail-soft, always exits 0. Never shipped.
# PowerShell 5.1, PURE ASCII, CRLF (repo tools convention).
#
# Reports:
#   1. Touch keyboard availability (TabTip.exe file + process + window).
#   2. Input pane state: IFrameworkInputPane::Location via CLSID_FrameworkInputPane
#      (supported API), plus TabTip/OSK process heuristics as a fallback.
#   2b. With -Toggle: performs ONE undocumented ITipInvocation::Toggle
#       (UIHostNoLaunch) — the exact call the host's tray item makes — then
#       re-reports Location() + IPTIP_Main_Window visibility. Mutating runs
#       require the explicit switch (repo convention); the default run stays
#       read-only.
#   3. Avro TIP registration state (HKLM CTF\TIP keys from the release
#      round-trip asserts) + InprocServer32 path.
#   4. EnableDesktopModeAutoInvoke / related registry knobs (HKLM + HKCU).
#   5. Which section-3 experiments (N1..N10) this machine can run.
#
# LIMITATION: Location() is queried through a hand-declared IUnknown vtable in
# Add-Type (CLSID {D5120AA3-...}, IID {5752238B-...}). If PowerShell cannot load
# or QI that COM object, the script falls back to process/window heuristics and
# says so explicitly. Without -Toggle, nothing here mutates the registry or
# launches TabTip.

param([switch]$Toggle)

$ErrorActionPreference = 'Continue'

function Line { param([string]$s) Write-Output $s }
function Head { param([string]$s) Write-Output ''; Write-Output ("== $s ==") }

Head 'Host'
Line ("  date       : " + (Get-Date).ToString('s'))
Line ("  user       : " + [Environment]::UserName)
Line ("  OS         : " + [Environment]::OSVersion.VersionString)
$cv = Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion' -ErrorAction SilentlyContinue
if ($cv) {
  Line ("  build      : {0} ({1})" -f $cv.CurrentBuild, $cv.DisplayVersion)
  Line ("  UBR        : " + $cv.UBR)
}
$wid = [Security.Principal.WindowsIdentity]::GetCurrent()
$pr = New-Object Security.Principal.WindowsPrincipal($wid)
$elevated = $pr.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
Line ("  elevated   : " + $elevated)
Line ("  account    : " + $wid.Name)

# --- C# interop (compiled once, fail-soft) ---
$interopOk = $false
try {
  Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;

public static class TkbNative
{
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left, Top, Right, Bottom; }

    [ComImport]
    [Guid("5752238B-24F0-495A-82F1-2FD593056796")]
    [InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    public interface IFrameworkInputPane
    {
        void Advise(IntPtr pWindow, IntPtr pHandler, out uint pdwCookie);
        void AdviseWithHWND(IntPtr hwnd, IntPtr pHandler, out uint pdwCookie);
        void Unadvise(uint dwCookie);
        void Location(out RECT prcInputPaneScreenLocation);
    }

    // Undocumented TabTip toggle (S19/S20) - the host's crates/host/src/tabtip.rs
    // declares the Rust twin; vtable slot 3 after QI/AddRef/Release.
    [ComImport]
    [Guid("37c994e7-432b-4834-a2f7-dce1f13b834b")]
    [InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    public interface ITipInvocation
    {
        void Toggle(IntPtr hwnd);
    }

    [DllImport("ole32.dll", PreserveSig = true)]
    private static extern int CoCreateInstance(ref Guid rclsid, IntPtr pUnkOuter,
        uint dwClsContext, ref Guid riid, out IntPtr ppv);

    [DllImport("user32.dll")]
    private static extern IntPtr GetDesktopWindow();

    [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern IntPtr FindWindow(string lpClassName, string lpWindowName);

    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool IsWindowVisible(IntPtr hWnd);

    public struct PaneResult
    {
        public int Hr;
        public bool GotRect;
        public int Left, Top, Right, Bottom;
    }

    public static PaneResult QueryLocation()
    {
        PaneResult r = new PaneResult();
        Guid clsid = new Guid("D5120AA3-46BA-44C5-822D-CA8092C1FC72");
        Guid iid = new Guid("5752238B-24F0-495A-82F1-2FD593056796");
        IntPtr p = IntPtr.Zero;
        int hr = CoCreateInstance(ref clsid, IntPtr.Zero, 1u, ref iid, out p);
        r.Hr = hr;
        if (hr != 0 || p == IntPtr.Zero) return r;
        try
        {
            object o = Marshal.GetObjectForIUnknown(p);
            IFrameworkInputPane pane = (IFrameworkInputPane)o;
            RECT rc;
            pane.Location(out rc);
            r.GotRect = true;
            r.Left = rc.Left; r.Top = rc.Top; r.Right = rc.Right; r.Bottom = rc.Bottom;
        }
        finally { Marshal.Release(p); }
        return r;
    }

    public static bool TabTipWindowVisible()
    {
        IntPtr h = FindWindow("IPTIP_Main_Window", null);
        return h != IntPtr.Zero && IsWindowVisible(h);
    }

    // ONE ITipInvocation::Toggle via UIHostNoLaunch. CLSCTX_INPROC_HANDLER |
    // CLSCTX_LOCAL_SERVER (2|4) - the same mask the host uses. Returns the
    // HRESULT (0 = the call went through; 0x80040154 = class not registered,
    // expected on some Win11 builds).
    public static int InvokeToggle()
    {
        Guid clsid = new Guid("4ce576fa-83dc-4f88-951c-9d0782b4e376");
        Guid iid = new Guid("37c994e7-432b-4834-a2f7-dce1f13b834b");
        IntPtr p = IntPtr.Zero;
        int hr = CoCreateInstance(ref clsid, IntPtr.Zero, 2u | 4u, ref iid, out p);
        if (hr != 0 || p == IntPtr.Zero) return hr;
        try
        {
            object o = Marshal.GetObjectForIUnknown(p);
            ITipInvocation tip = (ITipInvocation)o;
            tip.Toggle(GetDesktopWindow());
            return 0;
        }
        finally { Marshal.Release(p); }
    }
}
'@
  $interopOk = $true
} catch {
  Line ("interop: Add-Type failed - " + $_.Exception.Message)
}
Line ("  interop    : " + $interopOk)

# --- 1. Touch keyboard availability ---
Head '1. Touch keyboard availability'
$tabtipPath = Join-Path ${env:ProgramFiles} 'Common Files\Microsoft Shared\ink\TabTip.exe'
if (-not (Test-Path -LiteralPath $tabtipPath)) {
  $pf86 = ${env:ProgramFiles(x86)}
  if ($pf86) { $tabtipPath = Join-Path $pf86 'Common Files\Microsoft Shared\ink\TabTip.exe' }
}
$tabtipExists = Test-Path -LiteralPath $tabtipPath
Line ("  TabTip.exe path    : " + $(if ($tabtipExists) { $tabtipPath } else { 'NOT FOUND' }))
$tabtipProc = @(Get-Process -Name 'TabTip' -ErrorAction SilentlyContinue)
Line ("  TabTip process     : " + $(if ($tabtipProc.Count) { 'RUNNING (' + $tabtipProc.Count + ')' } else { 'not running' }))
$oskProc = @(Get-Process -Name 'osk' -ErrorAction SilentlyContinue)
Line ("  osk.exe process    : " + $(if ($oskProc.Count) { 'RUNNING' } else { 'not running' }))
$tkbWindow = 'unknown'
if ($interopOk) {
  try { $tkbWindow = [TkbNative]::TabTipWindowVisible() } catch { $tkbWindow = 'query failed: ' + $_.Exception.Message }
}
Line ("  TKB window visible : " + $tkbWindow + " (class IPTIP_Main_Window)")

# --- 2. Input pane location ---
Head '2. Input pane state (IFrameworkInputPane::Location)'
$rectSource = 'COM'
if ($interopOk) {
  try {
    $r = [TkbNative]::QueryLocation()
    if ($r.Hr -ne 0) {
      Line ("  Location() HR      : 0x{0:X8} (call failed)" -f $r.Hr)
      $rectSource = 'heuristic'
    } elseif (-not $r.GotRect) {
      Line ("  Location() HR      : 0x{0:X8} (no RECT returned)" -f $r.Hr)
      $rectSource = 'heuristic'
    } else {
      Line ("  Location() HR      : 0x{0:X8}" -f $r.Hr)
      Line ("  rect (screen)      : L={0} T={1} R={2} B={3}" -f $r.Left, $r.Top, $r.Right, $r.Bottom)
      $empty = ($r.Left -eq 0 -and $r.Top -eq 0 -and $r.Right -eq 0 -and $r.Bottom -eq 0)
      Line ("  pane showing       : " + $(if ($empty) { 'NO (empty rect)' } else { 'YES (non-empty rect)' }))
    }
  } catch {
    Line ("  Location() probe   : FAILED - " + $_.Exception.Message)
    $rectSource = 'heuristic'
  }
} else {
  Line '  Location() probe   : SKIPPED (interop unavailable)'
  $rectSource = 'heuristic'
}
Line ("  source             : " + $rectSource)
Line '  LIMITATION: QI of IFrameworkInputPane from PS 5.1 uses a hand-declared'
Line '  IUnknown vtable; when unavailable, "pane showing" falls back to the'
Line '  TabTip window + osk.exe heuristics above (not the supported API result).'

# --- 2b. Optional single ITipInvocation toggle (-Toggle) ---
Head '2b. ITipInvocation toggle (opt-in, #188)'
if ($Toggle) {
  if ($interopOk) {
    try {
      $hr = [TkbNative]::InvokeToggle()
      Line ("  Toggle() HR        : 0x{0:X8}" -f $hr)
      if ($hr -eq 0) { Line '  Toggle delivered (check state below)' }
      elseif ($hr -eq -2147221164) { Line '  0x80040154 REGDB_E_CLASSNOTREG - expected on some Win11 builds (host falls back to tabtip.exe /ManualLaunch)' }
      Start-Sleep -Milliseconds 800
      try {
        $r2 = [TkbNative]::QueryLocation()
        if ($r2.GotRect) {
          Line ("  rect after toggle  : L={0} T={1} R={2} B={3}" -f $r2.Left, $r2.Top, $r2.Right, $r2.Bottom)
          $empty2 = ($r2.Left -eq 0 -and $r2.Top -eq 0 -and $r2.Right -eq 0 -and $r2.Bottom -eq 0)
          Line ("  pane showing       : " + $(if ($empty2) { 'NO (empty rect)' } else { 'YES (non-empty rect)' }))
        } else {
          Line ("  Location() after toggle: HR 0x{0:X8} (no RECT)" -f $r2.Hr)
        }
      } catch { Line ("  Location() after toggle: FAILED - " + $_.Exception.Message) }
      try { Line ("  IPTIP_Main_Window visible: " + [TkbNative]::TabTipWindowVisible()) } catch { Line ("  window query failed: " + $_.Exception.Message) }
    } catch {
      Line ("  Toggle() FAILED    : " + $_.Exception.Message)
    }
  } else {
    Line '  SKIPPED (interop unavailable)'
  }
} else {
  Line '  not requested - default run is read-only; pass -Toggle to toggle once'
}

# --- 3. TIP registration state ---
Head '3. Avro TIP registration (HKLM CTF\TIP)'
$tipBase = 'HKLM:\SOFTWARE\Microsoft\CTF\TIP\{48E0917F-240B-4786-B6DF-9C20736E73E8}'
$bnProfile = '{9A808248-44DC-43D6-B384-0005C5626714}'
$enProfile = '{5F7B3C1D-9E42-4A81-8C0D-6A2B4E5F7C90}'
Line ("  TIP root key       : " + $(if (Test-Path -LiteralPath $tipBase) { 'PRESENT' } else { 'ABSENT' }))
$profiles = @(
  @('bn-IN legacy', '0x00000445', $bnProfile),
  @('bn-BD default', '0x00000845', $bnProfile),
  @('en-US fallback', '0x00000409', $enProfile)
)
$tipOk = $false
foreach ($p in $profiles) {
  $k = Join-Path (Join-Path (Join-Path $tipBase 'LanguageProfile') $p[1]) $p[2]
  $present = Test-Path -LiteralPath $k
  if ($p[1] -eq '0x00000845' -and $present) { $tipOk = $true }
  Line ("  {0,-15}: {1}" -f $p[0], $(if ($present) { 'PRESENT' } else { 'ABSENT' }))
}
$catKey = Join-Path $tipBase 'Category'
if (Test-Path -LiteralPath $catKey) {
  $cats = @(Get-ChildItem -LiteralPath $catKey -ErrorAction SilentlyContinue | ForEach-Object { $_.PSChildName })
  Line ("  Category subkeys   : " + $cats.Count)
  foreach ($c in $cats) { Line ("    " + $c) }
} else {
  Line '  Category subkeys   : ABSENT'
}
$inproc = 'HKLM:\SOFTWARE\Classes\CLSID\{48E0917F-240B-4786-B6DF-9C20736E73E8}\InprocServer32'
if (Test-Path -LiteralPath $inproc) {
  Line ("  InprocServer32     : " + (Get-ItemProperty -LiteralPath $inproc).'(default)')
} else {
  Line '  InprocServer32     : ABSENT'
}
Line '  NOTE: verify under CTF\TIP (not Windows\CurrentVersion\TSF\TIP).'

# --- 4. Registry knobs ---
Head '4. Desktop auto-invoke knobs (read-only)'
foreach ($hive in @('HKLM', 'HKCU')) {
  $k = Join-Path $hive 'SOFTWARE\Microsoft\TabletTip\1.7'
  $v = Get-ItemProperty -LiteralPath $k -Name 'EnableDesktopModeAutoInvoke' -ErrorAction SilentlyContinue
  $d = Get-ItemProperty -LiteralPath $k -Name 'DisableNewKeyboardExperience' -ErrorAction SilentlyContinue
  Line ("  {0} EnableDesktopModeAutoInvoke  : {1}" -f $hive, $(if ($null -ne $v) { $v.EnableDesktopModeAutoInvoke } else { 'ABSENT' }))
  Line ("  {0} DisableNewKeyboardExperience : {1}" -f $hive, $(if ($null -ne $d) { $d.DisableNewKeyboardExperience } else { 'ABSENT' }))
}
$k = 'HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\ImmersiveShell'
$t = Get-ItemProperty -LiteralPath $k -Name 'TabletMode' -ErrorAction SilentlyContinue
Line ("  ImmersiveShell\TabletMode : " + $(if ($null -ne $t) { $t.TabletMode } else { 'ABSENT' }))
Line '  MUTATION: N4 requires an elevated console (UAC auto-dismissed here).'

# --- 5. Experiment feasibility ---
Head '5. Runnable section-3 experiments on this machine'
$notepad = Join-Path $env:WINDIR 'System32\notepad.exe'
$hostTest = Join-Path $PSScriptRoot 'test-host-tray.ps1'
$rows = @(
  @('N1', 'Registry audit of TIP registration', 'YES', 'read-only; HKLM CTF\TIP'),
  @('N2', 'FrameworkInputPane::Location probe', $(if ($interopOk) { 'YES' } else { 'NO' }), 'supported API; see section 2 for vtable status'),
  @('N3', 'UIHostNoLaunch/ITipInvocation toggle', $(if ($tabtipExists) { 'YES (undocumented, dev tool only)' } else { 'NO' }), 'TabTip.exe presence'),
  @('N4', 'Registry simulation + repeat N3', $(if ($elevated) { 'YES' } else { 'ELEVATED CONSOLE REQUIRED' }), 'mutating; save/restore values'),
  @('N5', 'OSK typing into Notepad with TIP active', $(if ($tabtipExists -and $tipOk -and (Test-Path -LiteralPath $notepad)) { 'YES' } else { 'NO' }), 'OSK proxy for classic-layout keys'),
  @('N6', 'SendInput(KEYEVENTF_UNICODE) VK_PACKET', 'YES (scratch tool)', 'interactive desktop; capture red behavior'),
  @('N7', 'ITfFunctionProvider::GetFunction probe', 'NO (needs in-proc TSF harness)', 'COM vtable test, not this script'),
  @('N8', 'Instrumented debug build flags', 'NO (needs debug build)', 'source instrumentation required'),
  @('N9', 'Pure-helper unit tests', 'NO (needs source changes)', 'TDD, not this script'),
  @('N10', 'WM_HOTKEY mode-switch exercise', $(if ((Test-Path -LiteralPath $hostTest) -and $tipOk) { 'YES' } else { 'NO' }), 'tools/test-host-tray.ps1')
)
foreach ($row in $rows) {
  Line ("  {0}  {1,-46} {2,-36} {3}" -f $row[0], $row[1], $row[2], $row[3])
}

Head 'Summary'
Line ("  TabTip.exe available  : " + $tabtipExists)
Line ("  TIP registered (bn-BD): " + $tipOk)
Line ("  input pane source     : " + $rectSource)
Line ("  toggle requested      : " + $Toggle)
Line $(if ($Toggle) { '  Probe complete (one ITipInvocation toggle performed).' } else { '  Probe complete (diagnostic only; no changes made).' })
exit 0

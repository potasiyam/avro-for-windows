namespace AvroKeyboardConfig.Core;

/// What the app's unhandled-exception handlers do with one exception: log it
/// (only when DebugLogging was opted in), tell the user (a dialog), and whether
/// the app keeps running. Pure, so the policy is unit-tested without the WinUI
/// App lifecycle.
public readonly record struct ExceptionPolicy(bool Log, bool Notify, bool Continue)
{
    /// <param name="debugLogging">HKCU DebugLogging opt-in (default off).</param>
    /// <param name="startup">No main window exists yet: the failure is fatal to
    /// launch and the process exits after notifying.</param>
    /// <param name="canContinue">The event can suppress termination at all
    /// (WinUI UnhandledException can; AppDomain.UnhandledException cannot).</param>
    /// <param name="alreadyNotified">A runtime dialog was already shown this
    /// session: a repeating fault must not stack modal boxes.</param>
    public static ExceptionPolicy Decide(bool debugLogging, bool startup, bool canContinue, bool alreadyNotified = false) =>
        new(
            Log: debugLogging,
            // A startup failure must always reach the user: the log alone is
            // invisible and the app is about to die. At runtime the log is
            // enough when it is on; with it off the dialog is the only trace -
            // shown once per session, since a fault on a repeating path would
            // otherwise open a modal box per occurrence.
            Notify: startup || (!debugLogging && !alreadyNotified),
            // Suppress termination only while the app can keep running: a
            // startup failure has no window to keep, so it exits after the
            // dialog instead of lingering as a windowless process.
            Continue: canContinue && !startup);
}

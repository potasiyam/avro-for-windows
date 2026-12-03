using System.Threading;

namespace AvroKeyboardConfig.Core;

/// Single-instance + show-signal guard for the settings app (#65). Names
/// are shared with the host — Rust twin: crates/config/src/single.rs
/// (CONFIG_MUTEX_NAME / CONFIG_SHOW_EVENT_NAME). This process holds BOTH
/// kernel objects for its whole lifetime (holder rule: the signal dies
/// with the object, so the consumer must hold it); the host probes the
/// mutex and signals the event, never holding either. The host's own
/// `Local\AvroKeyboardConfig.*` pair is a DIFFERENT namespace — that mutex
/// is held by the host process itself, which is exactly why this app's
/// names live under `Local\AvroKeyboard.Config.*`.
public static class SingleInstance
{
    /// Mutex this process holds: "one settings window per session".
    public const string MutexName = @"Local\AvroKeyboard.Config.SingleInstance";

    /// Manual-reset event this process holds; the host (and our own second
    /// instance) Set() it to ask the existing window to reveal itself.
    public const string ShowEventName = @"Local\AvroKeyboard.Config.ShowSettings";

    /// Try to become the only instance. Returns the mutex to hold for the
    /// process lifetime (a garbage-collected owned Mutex would release the
    /// OS object — abandoned-mutex semantics), or null when another
    /// instance already holds it (caller signals ShowEventName and exits).
    /// Testable overload: production callers use the parameterless form.
    public static Mutex? TryAcquire(string name, out bool createdNew)
    {
        // initiallyOwned applies only when the mutex is CREATED here; on an
        // existing mutex we get an open handle and createdNew=false without
        // ownership — exactly the lose side of the race.
        var mutex = new Mutex(initiallyOwned: true, name, out createdNew);
        if (createdNew) return mutex;
        mutex.Dispose(); // closes only our open handle, never the winner's ownership
        return null;
    }

    /// Production name. See the testable overload.
    public static Mutex? TryAcquire(out bool createdNew) =>
        TryAcquire(MutexName, out createdNew);

    /// Create-or-open the show event; the returned handle (hold it for the
    /// process lifetime) is what keeps an outside signaler's Set() alive.
    /// Testable overload: production callers use the parameterless form.
    public static EventWaitHandle HoldShowEvent(string name) =>
        new(initialState: false, EventResetMode.ManualReset, name);

    /// Production name. See the testable overload.
    public static EventWaitHandle HoldShowEvent() => HoldShowEvent(ShowEventName);

    /// Signal the running instance to reveal its window. False when no
    /// instance holds the show event (nothing to reveal — quiet no-op).
    /// Testable overload: production callers use the parameterless form.
    public static bool SignalShow(string name)
    {
        if (!EventWaitHandle.TryOpenExisting(name, out var evt)) return false;
        using (evt) evt.Set();
        return true;
    }

    /// Production name. See the testable overload.
    public static bool SignalShow() => SignalShow(ShowEventName);
}

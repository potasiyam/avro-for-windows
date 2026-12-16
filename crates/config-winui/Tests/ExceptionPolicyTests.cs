using AvroKeyboardConfig.Core;
using Xunit;

namespace AvroKeyboardConfig.Core.Tests;

/// The unhandled-exception policy (#36 E.9): log only when DebugLogging was
/// opted in, always reach the user on a startup failure, and never leave a
/// windowless process running after one. Pure - the WinUI App lifecycle that
/// fires the events is not unit-testable.
public class ExceptionPolicyTests
{
    [Fact]
    public void Runtime_error_with_logging_on_goes_to_the_log_only()
    {
        var p = ExceptionPolicy.Decide(debugLogging: true, startup: false, canContinue: true);
        Assert.True(p.Log);
        Assert.False(p.Notify);
        Assert.True(p.Continue);
    }

    [Fact]
    public void Runtime_error_with_logging_off_notifies_and_keeps_running()
    {
        // No log means the dialog is the only record - and the app must not
        // die silently just because logging is disabled.
        var p = ExceptionPolicy.Decide(debugLogging: false, startup: false, canContinue: true);
        Assert.False(p.Log);
        Assert.True(p.Notify);
        Assert.True(p.Continue);
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void Startup_error_always_notifies_and_never_continues(bool debugLogging)
    {
        // A log alone is invisible, and with no window there is nothing to
        // keep running: notify, then the handler exits.
        var p = ExceptionPolicy.Decide(debugLogging, startup: true, canContinue: true);
        Assert.Equal(debugLogging, p.Log);
        Assert.True(p.Notify);
        Assert.False(p.Continue);
    }

    [Fact]
    public void Runtime_error_with_logging_off_notifies_only_once_per_session()
    {
        // A fault on a repeating path (layout pass, timer, per-keystroke
        // callback) must not stack one modal box per occurrence.
        var first = ExceptionPolicy.Decide(debugLogging: false, startup: false, canContinue: true);
        var second = ExceptionPolicy.Decide(debugLogging: false, startup: false, canContinue: true, alreadyNotified: true);
        Assert.True(first.Notify);
        Assert.False(second.Notify);
        Assert.True(second.Continue);
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void Startup_error_notifies_even_after_a_runtime_dialog(bool debugLogging)
    {
        var p = ExceptionPolicy.Decide(debugLogging, startup: true, canContinue: true, alreadyNotified: true);
        Assert.True(p.Notify);
        Assert.False(p.Continue);
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void Event_that_cannot_suppress_termination_never_continues(bool startup)
    {
        var p = ExceptionPolicy.Decide(debugLogging: true, startup, canContinue: false);
        Assert.False(p.Continue);
    }
}

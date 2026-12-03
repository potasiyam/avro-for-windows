using AvroKeyboardConfig.Core;
using Xunit;

namespace AvroKeyboardConfig.Core.Tests;

/// Single-instance guard semantics (#65). Hermetic: unique per-run names
/// (test method + pid), so a real running config app or host can never
/// flake these — same discipline as crates/config/src/single.rs tests.
public class SingleInstanceTests
{
    static string TestName(string suffix) =>
        $@"Local\AvroKeyboardConfig.Tests.{suffix}.{System.Diagnostics.Process.GetCurrentProcess().Id}";

    [Fact]
    public void First_acquire_wins_second_loses()
    {
        var name = TestName("acquire");
        var winner = SingleInstance.TryAcquire(name, out var createdNew);
        Assert.True(createdNew, "first acquire must create the mutex");
        Assert.NotNull(winner);
        using (winner)
        {
            Assert.Null(SingleInstance.TryAcquire(name, out var createdSecond));
            Assert.False(createdSecond, "second acquire must see the existing mutex");
        }
    }

    [Fact]
    public void Signal_reaches_the_holder_and_misses_quietly_without_one()
    {
        var name = TestName("signal");
        Assert.False(SingleInstance.SignalShow(name), "no holder: quiet miss");
        using var held = SingleInstance.HoldShowEvent(name);
        Assert.True(SingleInstance.SignalShow(name), "holder present: signal must land");
        Assert.True(held.WaitOne(0), "manual-reset event must observe the signal");
        held.Reset();
        Assert.False(held.WaitOne(0), "reset must clear the signal");
    }

    [Fact]
    public void Production_names_stay_pinned_to_the_host_twin()
    {
        // The host probes/signals exactly these names (crates/config/src/
        // single.rs CONFIG_*); a rename here silently breaks the tray
        // reveal path, so pin both sides of the contract.
        Assert.Equal(@"Local\AvroKeyboard.Config.SingleInstance", SingleInstance.MutexName);
        Assert.Equal(@"Local\AvroKeyboard.Config.ShowSettings", SingleInstance.ShowEventName);
    }
}

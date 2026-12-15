using AvroKeyboardConfig.Core;
using Xunit;

namespace AvroKeyboardConfig.Core.Tests;

/// The settings-app error-log contract (gate #66 criterion 3): timestamped
/// append, SwitchInterop's "switch:" prefix format, truncate-on-open past
/// MaxBytes, history kept under the cap, and the opt-in gate. All tests inject
/// a scratch path - the real %TEMP%\avro_cs_err.log is never touched.
public class DebugLogTests : IDisposable
{
    readonly string _path = Path.Combine(Path.GetTempPath(), $"avro_cs_gate66_{Guid.NewGuid():N}.log");

    // The sink is opt-in at runtime: these tests exercise the writing path,
    // so the gate is opened per test (xunit makes a fresh instance each time)
    // and restored to its default-off state in Dispose.
    public DebugLogTests() => DebugLog.Configure(true);

    [Fact]
    public void Appends_timestamped_line()
    {
        DebugLog.Append("hello 0x80004005", path: _path);
        var line = File.ReadAllText(_path);
        Assert.Matches(@"^\[\d{2}:\d{2}:\d{2}\.\d{3}\] hello 0x80004005$", line.TrimEnd('\n'));
    }

    [Fact]
    public void Prefix_matches_switchinterop_format()
    {
        DebugLog.Append("active profile", "switch", _path);
        Assert.Contains("] switch: active profile\n", File.ReadAllText(_path));
    }

    [Fact]
    public void Truncates_on_open_past_max_bytes()
    {
        File.WriteAllText(_path, new string('x', (int)DebugLog.MaxBytes + 1));
        DebugLog.Append("fresh", path: _path);
        var text = File.ReadAllText(_path);
        Assert.True(text.Length < DebugLog.MaxBytes, "log must be truncated, not appended");
        Assert.EndsWith("fresh\n", text);
        Assert.DoesNotContain("xxxx", text);
    }

    [Fact]
    public void Append_under_limit_keeps_history()
    {
        File.WriteAllText(_path, "old line\n");
        DebugLog.Append("new line", path: _path);
        var text = File.ReadAllText(_path);
        Assert.Contains("old line\n", text);
        Assert.Contains("new line\n", text);
    }

    // ---- opt-in gate (#36 E.9) ---------------------------------------------

    [Fact]
    public void Disabled_gate_writes_nothing()
    {
        DebugLog.Configure(false);
        DebugLog.Append("must not land", path: _path);
        Assert.False(File.Exists(_path), "no file may be created while logging is off");
    }

    [Fact]
    public void Configure_opens_and_closes_the_gate()
    {
        DebugLog.Configure(false);
        Assert.False(DebugLog.Enabled);
        DebugLog.Append("still nothing", path: _path);
        Assert.False(File.Exists(_path));

        DebugLog.Configure(true);
        Assert.True(DebugLog.Enabled);
        DebugLog.Append("now it lands", path: _path);
        Assert.Contains("now it lands", File.ReadAllText(_path));
    }

    [Theory]
    [InlineData("YES", true)]
    [InlineData("yes", true)]
    [InlineData(" TRUE ", true)]
    [InlineData("1", true)]
    [InlineData("NO", false)]
    [InlineData("false", false)]
    [InlineData("0", false)]
    [InlineData("garbage", false)]
    [InlineData("", false)]
    [InlineData(null, false)]
    public void Opt_in_dialect_matches_the_rust_twin(string? raw, bool expected) =>
        Assert.Equal(expected, DebugLog.EnabledFromValue(raw));

    public void Dispose()
    {
        DebugLog.Configure(false); // restore the production default
        try { File.Delete(_path); } catch { /* scratch cleanup, best effort */ }
    }
}

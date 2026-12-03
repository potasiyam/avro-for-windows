using AvroKeyboardConfig.Core;
using Xunit;

namespace AvroKeyboardConfig.Core.Tests;

/// The settings-app error-log contract (gate #66 criterion 3): timestamped
/// append, SwitchInterop's "switch:" prefix format, truncate-on-open past
/// MaxBytes, and history kept under the cap. All tests inject a scratch path -
/// the real %TEMP%\avro_cs_err.log is never touched.
public class DebugLogTests : IDisposable
{
    readonly string _path = Path.Combine(Path.GetTempPath(), $"avro_cs_gate66_{Guid.NewGuid():N}.log");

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

    public void Dispose()
    {
        try { File.Delete(_path); } catch { /* scratch cleanup, best effort */ }
    }
}

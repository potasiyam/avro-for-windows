using AvroKeyboardConfig.Core;
using Xunit;

namespace AvroKeyboardConfig.Core.Tests;

/// The About page's host row: the host's published full version while it
/// runs, else the PE base labelled honestly as base.
public class HostStatusTests
{
    const string Suffix = " (base)";

    [Fact]
    public void Running_host_shows_the_published_full_version()
    {
        Assert.Equal("0.0.1-alpha.5",
            HostStatus.HostVersionText("0.0.1-alpha.5", "0.0.1", hostRunning: true, Suffix));
    }

    [Fact]
    public void Stopped_host_falls_back_to_the_labelled_base()
    {
        Assert.Equal("0.0.1 (base)",
            HostStatus.HostVersionText("0.0.1-alpha.5", "0.0.1", hostRunning: false, Suffix));
    }

    [Fact]
    public void Stopped_host_with_full_PE_string_shows_it_verbatim()
    {
        // #105: the host PE string now carries the full version, which does not
        // parse as System.Version - no "(base)" suffix, shown as-is.
        Assert.Equal("0.0.1-alpha.9",
            HostStatus.HostVersionText(null, "0.0.1-alpha.9", hostRunning: false, Suffix));
    }

    [Theory]
    [InlineData(null)]
    [InlineData("")]
    [InlineData("   ")]
    public void Missing_or_blank_published_value_falls_back_even_when_running(string? published)
    {
        Assert.Equal("0.0.1 (base)",
            HostStatus.HostVersionText(published, "0.0.1", hostRunning: true, Suffix));
    }

    [Fact]
    public void Not_installed_base_is_preserved_verbatim()
    {
        // "not installed (base)" is nonsense: the suffix only labels a real
        // version.
        Assert.Equal("not installed",
            HostStatus.HostVersionText(null, "not installed", hostRunning: false, Suffix));
    }

    [Fact]
    public void Unknown_base_is_preserved_verbatim()
    {
        Assert.Equal("unknown",
            HostStatus.HostVersionText(null, "unknown", hostRunning: false, Suffix));
    }

    [Fact]
    public void Trust_rule_follows_the_mutex_lifetime()
    {
        // Hold a TEST-named mutex as the trust signal: HostRunning is
        // injectable so this never depends on a real host.
        string name = TestMutexName();
        using (var held = new Mutex(false, name))
        {
            Assert.True(HostStatus.HostRunning(name), "held mutex must read as running");
        }
        Assert.False(HostStatus.HostRunning(name), "released mutex must read as stopped");
    }

    [Fact]
    public void Stale_published_value_is_ignored_when_the_mutex_is_absent()
    {
        // A host killed without Exit leaves HostVersion behind; the liveness
        // gate must win over the value.
        string name = TestMutexName();
        Assert.False(HostStatus.HostRunning(name));
        Assert.Equal("0.0.1 (base)",
            HostStatus.HostVersionText("0.0.1-alpha.5", "0.0.1", HostStatus.HostRunning(name), Suffix));
    }

    /// Cross-language parity pin: the C# mirrors of the Rust constants must
    /// stay byte-equal, or a rename silently degrades About to "(base)".
    [Fact]
    public void Constants_match_their_Rust_twins()
    {
        string root = RepoRoot();
        string hostStatus = File.ReadAllText(Path.Combine(root, "crates", "config", "src", "host_status.rs"));
        string single = File.ReadAllText(Path.Combine(root, "crates", "config", "src", "single.rs"));
        Assert.Equal(RustStrConst(hostStatus, "KEY_HOST_VERSION"), HostStatus.KeyHostVersion);
        Assert.Equal(RustStrConst(hostStatus, "KEY_MODE_SWITCH_HOTKEY_STATUS"), HostStatus.KeyModeSwitchHotkeyStatus);
        Assert.Equal(RustStrConst(single, "MUTEX_NAME"), HostStatus.HostMutexName);
    }

    // Issue #115 verdict table for one just-saved combo (vk=123 mods=2 v=7).
    [Theory]
    [InlineData("123|2|1|7", true, HostStatus.HotkeyRegVerdict.Confirmed)]
    [InlineData("123|2|0|7", true, HostStatus.HotkeyRegVerdict.Failed)]
    [InlineData("124|2|0|7", true, HostStatus.HotkeyRegVerdict.Pending)]
    [InlineData("123|3|0|7", true, HostStatus.HotkeyRegVerdict.Pending)]
    [InlineData("123|2|0|8", true, HostStatus.HotkeyRegVerdict.Pending)]
    [InlineData("123|2|0|7", false, HostStatus.HotkeyRegVerdict.Unknown)]
    [InlineData(null, true, HostStatus.HotkeyRegVerdict.Pending)]
    [InlineData("", true, HostStatus.HotkeyRegVerdict.Pending)]
    [InlineData("1|2|3", true, HostStatus.HotkeyRegVerdict.Pending)]
    [InlineData("1|2|2|3", true, HostStatus.HotkeyRegVerdict.Pending)]
    [InlineData("1|2|1|3|4", true, HostStatus.HotkeyRegVerdict.Pending)]
    public void Hotkey_registration_verdict(
        string? published, bool hostRunning, HostStatus.HotkeyRegVerdict expected) =>
        Assert.Equal(expected,
            HostStatus.HotkeyRegistrationVerdict(published, 123, 2, 7, hostRunning));

    [Fact]
    public void TryParse_hotkey_status_round_trips()
    {
        Assert.True(HostStatus.TryParseHotkeyStatus("123|2|1|7", out var ok));
        Assert.Equal(new HostStatus.ParsedHotkeyStatus(123, 2, true, 7), ok);
        Assert.True(HostStatus.TryParseHotkeyStatus("0|0|0|0", out var zero));
        Assert.Equal(new HostStatus.ParsedHotkeyStatus(0, 0, false, 0), zero);
        Assert.False(HostStatus.TryParseHotkeyStatus("1|2|2|3", out _));
        Assert.False(HostStatus.TryParseHotkeyStatus(null, out _));
    }

    static string TestMutexName() =>
        $@"Local\AvroKeyboardConfig.HostStatusTest.{Guid.NewGuid():N}";

    /// Repo root: walk up from the test binary to the folder holding Cargo.toml.
    static string RepoRoot()
    {
        for (var d = new DirectoryInfo(AppContext.BaseDirectory); d is not null; d = d.Parent)
            if (File.Exists(Path.Combine(d.FullName, "Cargo.toml")))
                return d.FullName;
        throw new InvalidOperationException("repo root (Cargo.toml) not found above the test binary");
    }

    /// The value of `pub const NAME: &str = "...";` with Rust's `\\`/`\"`
    /// escapes resolved.
    static string RustStrConst(string source, string name)
    {
        var m = System.Text.RegularExpressions.Regex.Match(
            source, $@"pub const {name}: &str = ""((?:[^""\\]|\\.)*)"";");
        Assert.True(m.Success, $"missing Rust const {name}");
        return m.Groups[1].Value.Replace(@"\\", @"\").Replace(@"\""", "\"");
    }
}

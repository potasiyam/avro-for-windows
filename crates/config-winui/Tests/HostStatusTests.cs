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
        Assert.Equal("not installed (base)",
            HostStatus.HostVersionText(null, "not installed", hostRunning: false, Suffix));
    }
}

using System.Text.RegularExpressions;
using AvroKeyboardConfig.Core;
using Xunit;

namespace AvroKeyboardConfig.Core.Tests;

/// About "Last check" text (#108): the timestamp must render as invariant
/// ISO (yyyy-MM-dd HH:mm) — never the locale-dependent "g" shape, which
/// reads as US MM/dd on en-US format locales. Pure formatter: no registry.
public class UpdateStateTests
{
    [Theory]
    [InlineData(0)]
    [InlineData(-42)]
    public void Non_positive_unix_still_says_Never(long unix)
        => Assert.Equal("Never", UpdateState.LastCheckText(unix));

    [Fact]
    public void Valid_unix_renders_invariant_iso_shape()
    {
        var text = UpdateState.LastCheckText(1766222100);
        // yyyy-MM-dd HH:mm — machine-timezone independent shape (local wall
        // time moves, the format does not).
        Assert.Matches(@"^\d{4}-\d{2}-\d{2} \d{2}:\d{2}$", text);
        Assert.DoesNotContain('/', text); // no locale date separator survives
    }

    [Fact]
    public void Extremes_beyond_unix_range_fall_back_to_Never()
        => Assert.Equal("Never", UpdateState.LastCheckText(long.MaxValue));
}

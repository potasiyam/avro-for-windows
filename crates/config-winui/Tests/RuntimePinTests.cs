using System.Runtime.InteropServices;
using AvroKeyboardConfig.Core;
using Xunit;

namespace AvroKeyboardConfig.Core.Tests;

/// The runtime-repair contract: pin parsing/validation, SHA-256 verification,
/// and parity between the constants compiled into the app and
/// data/runtime-installers.pin. No network access here.
public class RuntimePinTests
{
    const string SampleLine =
        "windowsappruntimeinstall-x64.exe|https://aka.ms/windowsappsdk/1.8/1.8.260921001/windowsappruntimeinstall-x64.exe|7c092e85fc1e3e7cb2bd7d549aaab03caf924131f15d9b20b1855457a98205aa";

    // 64-char non-hex / hex digests for the malformed-line cases.
    const string HexZ64 = "zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz";
    const string HexA64 = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    [Fact]
    public void Parse_line_accepts_the_pin_shape()
    {
        var pin = RuntimePin.ParseLine(SampleLine);
        Assert.Equal("windowsappruntimeinstall-x64.exe", pin.Name);
        Assert.Equal(RuntimePinCatalog.X64Url, pin.Url);
        Assert.Equal(RuntimePinCatalog.X64Sha256, pin.Sha256);
    }

    [Fact]
    public void Parse_line_normalizes_hash_case()
    {
        var pin = RuntimePin.ParseLine(SampleLine.Replace(RuntimePinCatalog.X64Sha256, RuntimePinCatalog.X64Sha256.ToUpperInvariant()));
        Assert.Equal(RuntimePinCatalog.X64Sha256, pin.Sha256);
    }

    [Theory]
    [InlineData("only-one-field")]
    [InlineData("name|https://aka.ms/x.exe")]
    [InlineData("name|https://aka.ms/x.exe|" + HexZ64)]
    [InlineData("x.exe|http://aka.ms/x.exe|" + HexA64)]                         // not https
    [InlineData("x.exe|https://aka.ms/y.exe|" + HexA64)]                        // name/url mismatch
    [InlineData("x.exe|https://aka.ms/x.exe?q=1|" + HexA64)]                    // query
    [InlineData("|https://aka.ms/x.exe|" + HexA64)]                             // empty name
    [InlineData("x.exe|not a url|" + HexA64)]
    public void Parse_line_rejects_untrusted_lines(string line) =>
        Assert.Throws<FormatException>(() => RuntimePin.ParseLine(line));

    [Fact]
    public void Parse_file_skips_comments_and_blank_lines()
    {
        var pins = RuntimePin.ParseFile("# header\r\n\r\n" + SampleLine + "\r\n# tail\r\n");
        Assert.Single(pins);
        Assert.Equal("windowsappruntimeinstall-x64.exe", pins[0].Name);
    }

    [Fact]
    public void File_name_comes_from_the_url()
    {
        Assert.Equal("windowsappruntimeinstall-x64.exe",
            RuntimeInstaller.FileNameFromUrl(RuntimePinCatalog.X64Url));
        Assert.Throws<ArgumentException>(() =>
            RuntimeInstaller.FileNameFromUrl("https://aka.ms/"));
        Assert.Throws<ArgumentException>(() =>
            RuntimeInstaller.FileNameFromUrl("https://aka.ms/x.exe#frag"));
    }

    [Fact]
    public void Sha256_matches_known_vectors()
    {
        // SHA-256("abc"), the NIST FIPS 180-2 vector.
        const string abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        Assert.Equal(abc, RuntimeInstaller.Sha256Hex("abc"u8));
        Assert.True(RuntimeInstaller.Sha256Matches(abc.ToUpperInvariant(), abc));
        Assert.False(RuntimeInstaller.Sha256Matches(abc, RuntimePinCatalog.X64Sha256));
        Assert.False(RuntimeInstaller.Sha256Matches("", abc));
    }

    [Fact]
    public void Verify_file_hashes_the_whole_file()
    {
        var path = Path.GetTempFileName();
        try
        {
            File.WriteAllText(path, "abc");
            Assert.True(RuntimeInstaller.VerifyFile(path, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"));
            Assert.False(RuntimeInstaller.VerifyFile(path, RuntimePinCatalog.X64Sha256));
        }
        finally
        {
            File.Delete(path);
        }
    }

    [Fact]
    public void For_architecture_selects_the_matching_pin()
    {
        Assert.Equal(RuntimePinCatalog.X64, RuntimePinCatalog.ForArchitecture(Architecture.X64));
        Assert.Equal(RuntimePinCatalog.Arm64, RuntimePinCatalog.ForArchitecture(Architecture.Arm64));
        Assert.Throws<PlatformNotSupportedException>(() =>
            RuntimePinCatalog.ForArchitecture(Architecture.X86));
        Assert.Equal(RuntimePinCatalog.ForArchitecture(RuntimeInformation.ProcessArchitecture),
            RuntimePinCatalog.Current);
    }

    /// Drift guard: the constants compiled into the app must equal the pin
    /// file line for their architecture. A pin bump that misses
    /// RuntimePinCatalog fails here instead of shipping a stale URL/hash.
    [Fact]
    public void Catalog_constants_match_the_pin_file()
    {
        var pins = RuntimePin.ParseFile(File.ReadAllText(PinFile()));
        Assert.Equal(pins.Count, pins.Select(p => p.Name).Distinct().Count());

        var byName = pins.ToDictionary(p => p.Name);
        foreach (var (arch, expected) in new[]
                 {
                     (Architecture.X64, RuntimePinCatalog.X64),
                     (Architecture.Arm64, RuntimePinCatalog.Arm64),
                 })
        {
            Assert.True(byName.TryGetValue(expected.Name, out var actual),
                $"data/runtime-installers.pin has no line for {expected.Name} ({arch})");
            Assert.Equal(expected, actual);
        }
    }

    /// The pinned URL must stay on the official https endpoint with the exact
    /// installer file name - the same invariant the setup bundle build asserts.
    [Fact]
    public void Pinned_urls_are_official_https_installers()
    {
        foreach (var pin in RuntimePin.ParseFile(File.ReadAllText(PinFile())))
        {
            var uri = new Uri(pin.Url);
            Assert.Equal(Uri.UriSchemeHttps, uri.Scheme);
            Assert.Equal("aka.ms", uri.Host);
            Assert.Equal(pin.Name, uri.Segments[^1]);
            Assert.EndsWith(".exe", pin.Name, StringComparison.OrdinalIgnoreCase);
        }
    }

    /// Walk up from the test binary to the repo root (the folder that owns
    /// data/runtime-installers.pin).
    static string PinFile()
    {
        for (var d = new DirectoryInfo(AppContext.BaseDirectory); d is not null; d = d.Parent)
        {
            var candidate = Path.Combine(d.FullName, "data", "runtime-installers.pin");
            if (File.Exists(candidate)) return candidate;
        }
        throw new FileNotFoundException("data/runtime-installers.pin not found above the test output");
    }
}

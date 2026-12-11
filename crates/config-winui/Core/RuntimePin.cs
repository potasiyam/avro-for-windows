using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;

namespace AvroKeyboardConfig.Core;

/// <summary>
/// One pinned Windows App SDK runtime installer, as written in
/// <c>data/runtime-installers.pin</c> (one <c>name|url|sha256</c> line per
/// architecture). The pin file is the supply-chain contract shared with the
/// Burn setup bundle; <see cref="RuntimePinCatalog"/> mirrors it in code and a
/// unit test fails when the two drift.
/// </summary>
public sealed record RuntimePin(string Name, string Url, string Sha256)
{
    public const int Sha256HexLength = 64;

    public static bool IsSha256(string? value) =>
        value is { Length: Sha256HexLength } &&
        value.All(c => c is >= '0' and <= '9' or >= 'a' and <= 'f' or >= 'A' and <= 'F');

    /// <summary>
    /// Parse one pin line. Rejects anything the install path cannot trust: a
    /// wrong field count, an empty name, a non-https URL, a URL whose file name
    /// is not the pinned installer name, a query/fragment, or a bad hash.
    /// </summary>
    public static RuntimePin ParseLine(string line)
    {
        var parts = line.Trim().Split('|');
        if (parts.Length != 3)
            throw new FormatException($"runtime pin: expected name|url|sha256, got {parts.Length} fields: '{line}'");
        var (name, url, sha256) = (parts[0].Trim(), parts[1].Trim(), parts[2].Trim());
        if (name.Length == 0 || name.IndexOfAny(['\\', '/', ':']) >= 0)
            throw new FormatException($"runtime pin: bad installer name '{name}'");
        if (!Uri.TryCreate(url, UriKind.Absolute, out var uri) || uri.Scheme != Uri.UriSchemeHttps)
            throw new FormatException($"runtime pin: not an absolute https URL: '{url}'");
        if (uri.Query.Length > 0 || uri.Fragment.Length > 0)
            throw new FormatException($"runtime pin: URL must not carry a query or fragment: '{url}'");
        if (RuntimeInstaller.FileNameFromUrl(url) != name)
            throw new FormatException($"runtime pin: URL file name does not match '{name}': '{url}'");
        if (!IsSha256(sha256))
            throw new FormatException($"runtime pin: sha256 is not 64 hex characters for '{name}'");
        return new RuntimePin(name, url, sha256.ToLowerInvariant());
    }

    /// <summary>Parse the whole pin file: blank lines and <c>#</c> comments are skipped.</summary>
    public static IReadOnlyList<RuntimePin> ParseFile(string text) =>
        text.Split('\n')
            .Select(l => l.TrimEnd('\r'))
            .Where(l => l.Length > 0 && !l.TrimStart().StartsWith('#'))
            .Select(ParseLine)
            .ToList();
}

/// <summary>
/// The pinned installers embedded in the app, per architecture. Values are
/// copied from <c>data/runtime-installers.pin</c>; <c>RuntimePinTests</c>
/// re-parses that file and asserts equality, so a pin bump that misses the app
/// fails the test run instead of shipping a stale URL/hash.
/// </summary>
public static class RuntimePinCatalog
{
    // x64 line of data/runtime-installers.pin.
    public const string X64Name = "windowsappruntimeinstall-x64.exe";
    public const string X64Url = "https://aka.ms/windowsappsdk/1.8/1.8.260921001/windowsappruntimeinstall-x64.exe";
    public const string X64Sha256 = "7c092e85fc1e3e7cb2bd7d549aaab03caf924131f15d9b20b1855457a98205aa";

    // arm64 line of data/runtime-installers.pin.
    public const string Arm64Name = "windowsappruntimeinstall-arm64.exe";
    public const string Arm64Url = "https://aka.ms/windowsappsdk/1.8/1.8.260921001/windowsappruntimeinstall-arm64.exe";
    public const string Arm64Sha256 = "03f25794a74f0881ddfc4a7c35082db1ba5a5a4d91b1fa755ac916eca880771f";

    public static RuntimePin X64 => new(X64Name, X64Url, X64Sha256);
    public static RuntimePin Arm64 => new(Arm64Name, Arm64Url, Arm64Sha256);

    /// <summary>The pinned installer for an architecture; the app ships x64 and arm64 only.</summary>
    public static RuntimePin ForArchitecture(Architecture arch) => arch switch
    {
        Architecture.X64 => X64,
        Architecture.Arm64 => Arm64,
        _ => throw new PlatformNotSupportedException(
            $"no pinned Windows App SDK runtime installer for {arch}"),
    };

    public static RuntimePin Current => ForArchitecture(RuntimeInformation.ProcessArchitecture);
}

/// <summary>Download/verify helpers shared by the app and its tests (no I/O beyond a local file).</summary>
public static class RuntimeInstaller
{
    /// <summary>
    /// The installer file name in a pinned URL. Absolute https URLs only, no
    /// query/fragment, non-empty last segment.
    /// </summary>
    public static string FileNameFromUrl(string url)
    {
        if (!Uri.TryCreate(url, UriKind.Absolute, out var uri) || uri.Scheme != Uri.UriSchemeHttps)
            throw new ArgumentException($"not an absolute https URL: '{url}'", nameof(url));
        if (uri.Query.Length > 0 || uri.Fragment.Length > 0)
            throw new ArgumentException($"URL must not carry a query or fragment: '{url}'", nameof(url));
        var name = uri.Segments.Length > 0 ? uri.Segments[^1].Trim('/') : "";
        if (name.Length == 0)
            throw new ArgumentException($"URL has no file name: '{url}'", nameof(url));
        return name;
    }

    public static string Sha256Hex(ReadOnlySpan<byte> data) =>
        Convert.ToHexString(SHA256.HashData(data)).ToLowerInvariant();

    /// <summary>Constant-time hex comparison (case-insensitive); false on any length/format mismatch.</summary>
    public static bool Sha256Matches(string actualHex, string expectedHex) =>
        RuntimePin.IsSha256(actualHex) && RuntimePin.IsSha256(expectedHex) &&
        CryptographicOperations.FixedTimeEquals(
            Encoding.ASCII.GetBytes(actualHex.ToLowerInvariant()),
            Encoding.ASCII.GetBytes(expectedHex.ToLowerInvariant()));

    /// <summary>Hash a file and compare it with a pinned hex digest.</summary>
    public static bool VerifyFile(string path, string expectedSha256)
    {
        using var stream = File.OpenRead(path);
        return Sha256Matches(Convert.ToHexString(SHA256.HashData(stream)), expectedSha256);
    }

    /// <summary>Hash an already-open stream (rewound to 0) and compare it with a pinned hex digest.</summary>
    public static bool VerifyStream(Stream stream, string expectedSha256)
    {
        stream.Position = 0;
        return Sha256Matches(Convert.ToHexString(SHA256.HashData(stream)), expectedSha256);
    }
}

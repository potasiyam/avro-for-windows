using System.Runtime.InteropServices;
using System.Text;
using System.Text.Json;
using System.Text.Json.Serialization;

namespace AvroKeyboardConfig.Core;

public sealed record ParseResult(string Output, List<string> Candidates, bool Db);

/// Wire DTO for parser_capi's avro_parse — the serde side parses these exact
/// keys (crates/parser-capi), so JsonPropertyName pins the wire format
/// byte-identical to the previous anonymous-object shape.
internal sealed record AvroParseRequest(
    [property: JsonPropertyName("input")] string Input,
    [property: JsonPropertyName("mode")] string Mode,
    [property: JsonPropertyName("autocorrect")] bool Autocorrect,
    [property: JsonPropertyName("jo_nukta")] bool JoNukta,
    [property: JsonPropertyName("pipe_to_dot")] bool PipeToDot,
    [property: JsonPropertyName("save_candidate")] bool SaveCandidate,
    [property: JsonPropertyName("smart_rank")] bool SmartRank,
    [property: JsonPropertyName("predict")] bool Predict,
    [property: JsonPropertyName("word_completion")] bool WordCompletion,
    [property: JsonPropertyName("db_path")] string DbPath,
    [property: JsonPropertyName("dict_path")] string DictPath);

/// NativeAOT: reflection-based JsonSerializer.Serialize is disabled under
/// PublishAot (IL3050/IL2026 — it crashed at runtime in the AOT probe), so
/// requests go through this source-generated context. The response side uses
/// JsonDocument.Parse, which is reflection-free and AOT-safe as-is.
[JsonSerializable(typeof(AvroParseRequest))]
internal sealed partial class ParserJsonContext : JsonSerializerContext;

/// P/Invoke bridge to parser_capi.dll (crates/parser-capi). Loaded lazily by
/// walking up from the app dir to the workspace's target\debug — no copy step.
public static class ParserEngine
{
    [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
    delegate IntPtr AvroParseDelegate(IntPtr jsonPtr);

    [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
    delegate void AvroFreeDelegate(IntPtr ptr);

    static IntPtr _lib;
    static AvroParseDelegate? _parse;
    static AvroFreeDelegate? _free;
    static string _dbPath = "", _dictPath = "";

    public static bool Loaded => _lib != IntPtr.Zero && _parse is not null && _free is not null;

    /// Why the last load/translate failed, for the Playground note. Null after
    /// a successful call. The UI appends it to the generic offline copy so a
    /// present-but-unusable shim is distinguishable from a missing one.
    public static string? LastError { get; private set; }

    /// Translate under an explicit options snapshot — no hidden global state.
    /// Callers pass what they show: AppState.Options in the app,
    /// Persist.LoadOptions() in --selftest/tests.
    public static ParseResult? Translate(string input, EngineOptions options)
    {
        if (!EnsureLoaded()) return null;
        var o = options;
        var request = new AvroParseRequest(
            input,
            o.PhoneticMode.ToString().ToUpperInvariant(),
            o.Autocorrect,
            o.EnableJoNukta,
            o.PipeToDot,
            o.SaveCandidate,
            o.SmartRank,
            o.Predict,
            o.WordCompletion,
            _dbPath,
            _dictPath);
        string req = JsonSerializer.Serialize(request, ParserJsonContext.Default.AvroParseRequest);
        byte[] bytes = Encoding.UTF8.GetBytes(req);
        IntPtr inPtr = Marshal.AllocHGlobal(bytes.Length + 1);
        try
        {
            Marshal.Copy(bytes, 0, inPtr, bytes.Length);
            Marshal.WriteByte(inPtr, bytes.Length, 0);
            IntPtr ret = _parse!(inPtr);
            if (ret == IntPtr.Zero)
            {
                LastError = "parser_capi returned no result";
                return null;
            }
            try
            {
                string json = Marshal.PtrToStringUTF8(ret) ?? "";
                using var doc = JsonDocument.Parse(json);
                var root = doc.RootElement;
                if (root.TryGetProperty("error", out var error))
                {
                    // The shim's own reason ("bad request", ...) used to be
                    // discarded, so every failure looked like a missing DLL.
                    LastError = $"parser_capi: {error.GetString() ?? "error"}";
                    return null;
                }
                var result = new ParseResult(
                    root.GetProperty("output").GetString() ?? "",
                    root.GetProperty("candidates").EnumerateArray()
                        .Select(c => c.GetString() ?? "").ToList(),
                    root.GetProperty("db").GetBoolean());
                LastError = null;
                return result;
            }
            finally
            {
                _free!(ret);
            }
        }
        finally
        {
            Marshal.FreeHGlobal(inPtr);
        }
    }

    static bool EnsureLoaded() => Loaded || TryLoadFrom(CandidatePaths());

    /// Load the first usable shim from <paramref name="candidates"/>. A DLL
    /// that loads but is NOT the parser shim (stale/wrong copy beside the exe)
    /// is freed and skipped instead of poisoning the process: the old code
    /// cached the handle, so `Loaded` lied, `_parse` stayed null, and the
    /// Playground probe threw EntryPointNotFoundException. Kept internal so
    /// the test suite can drive it with a throwaway directory.
    internal static bool TryLoadFrom(IEnumerable<string> candidates)
    {
        LastError = null;
        foreach (string path in candidates.Distinct())
        {
            if (!File.Exists(path))
            {
                LastError ??= $"parser_capi.dll not found (searched {Path.GetDirectoryName(path)})";
                continue;
            }
            IntPtr lib;
            try
            {
                lib = NativeLibrary.Load(path);
            }
            catch (Exception ex)
            {
                LastError = $"parser_capi load failed: {path}: {ex.Message}";
                continue;
            }
            try
            {
                var parse = Marshal.GetDelegateForFunctionPointer<AvroParseDelegate>(
                    NativeLibrary.GetExport(lib, "avro_parse"));
                var free = Marshal.GetDelegateForFunctionPointer<AvroFreeDelegate>(
                    NativeLibrary.GetExport(lib, "avro_free"));
                // Everything fallible runs BEFORE the fields are published: a
                // throw here must never leave Loaded=true over a freed module.
                ResolveDataPaths(Path.GetDirectoryName(Path.GetFullPath(path))!);
                _parse = parse;
                _free = free;
                _lib = lib;
                LastError = null;
                return true;
            }
            catch (Exception ex)
            {
                LastError = $"parser_capi rejected: {path}: {ex.Message}";
                NativeLibrary.Free(lib);
            }
        }
        return false;
    }

    static IEnumerable<string> CandidatePaths() =>
        CandidatePaths(AppContext.BaseDirectory, File.Exists);

    /// Candidate shim paths for <paramref name="startDir"/>, in load order.
    /// The app's own directory is the only unconditional source: an installed
    /// app must never load a DLL planted in an ancestor (C:\Users\&lt;user&gt;
    /// is a writable ancestor of many install dirs). Ancestor probing is a
    /// developer-only affordance, gated on a Cargo.toml repo marker and
    /// bounded by the repo root — it never looks above it. Pure for the test
    /// suite: file existence is injected.
    internal static IEnumerable<string> CandidatePaths(string startDir, Func<string, bool> fileExists)
    {
        string appDir = Path.GetFullPath(startDir);
        yield return Path.Combine(appDir, "parser_capi.dll");

        string? repoRoot = FindRepoRoot(appDir, fileExists);
        if (repoRoot is null) yield break; // installed layout: app dir only

        for (var dir = new DirectoryInfo(appDir); dir is not null; dir = dir.Parent)
        {
            if (!PathsEqual(dir.FullName, appDir))
            {
                string local = Path.Combine(dir.FullName, "parser_capi.dll");
                if (fileExists(local)) yield return local;
            }
            string target = Path.Combine(dir.FullName, "target", "debug", "parser_capi.dll");
            if (fileExists(target)) yield return target;
            if (PathsEqual(dir.FullName, repoRoot)) yield break;
        }
    }

    /// Nearest ancestor of <paramref name="startDir"/> (inclusive) carrying a
    /// Cargo.toml, or null outside a cargo checkout.
    static string? FindRepoRoot(string startDir, Func<string, bool> fileExists)
    {
        var dir = new DirectoryInfo(startDir);
        for (int i = 0; i < 32 && dir is not null; i++, dir = dir.Parent)
            if (fileExists(Path.Combine(dir.FullName, "Cargo.toml")))
                return dir.FullName;
        return null;
    }

    static bool PathsEqual(string a, string b) =>
        string.Equals(
            Path.TrimEndingDirectorySeparator(Path.GetFullPath(a)),
            Path.TrimEndingDirectorySeparator(Path.GetFullPath(b)),
            StringComparison.OrdinalIgnoreCase);

    /// This repo's data/ payload folder is absent — the payloads live in the
    /// sibling avro-for-windows repo — so hand the shim exact paths when
    /// either layout is found (its own walk-up can't know the sibling name).
    static void ResolveDataPaths(string dllDir)
    {
        _dbPath = FindData(dllDir, "Database.db3") ?? "";
        _dictPath = FindData(dllDir, "autodict.dct") ?? "";
    }

    /// Walk up from <paramref name="startDir"/> looking for <paramref
    /// name="file"/> in a data\ subfolder (this repo) or under an
    /// avro-for-windows sibling (the payload repo layout).
    public static string? FindData(string startDir, string file)
    {
        var dir = new DirectoryInfo(startDir);
        for (int i = 0; i < 12 && dir is not null; i++, dir = dir.Parent)
        {
            foreach (string candidate in new[]
            {
                Path.Combine(dir.FullName, "data", file),
                Path.Combine(dir.FullName, "avro-for-windows", "data", file),
            })
                if (File.Exists(candidate)) return candidate;
        }
        return null;
    }
}

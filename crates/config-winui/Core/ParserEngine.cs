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

    public static bool Loaded => _lib != IntPtr.Zero;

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
            if (ret == IntPtr.Zero) return null;
            try
            {
                string json = Marshal.PtrToStringUTF8(ret) ?? "";
                using var doc = JsonDocument.Parse(json);
                var root = doc.RootElement;
                if (root.TryGetProperty("error", out _)) return null;
                var result = new ParseResult(
                    root.GetProperty("output").GetString() ?? "",
                    root.GetProperty("candidates").EnumerateArray()
                        .Select(c => c.GetString() ?? "").ToList(),
                    root.GetProperty("db").GetBoolean());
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

    static bool EnsureLoaded()
    {
        if (_lib != IntPtr.Zero) return true;
        foreach (string path in CandidatePaths().Distinct())
        {
            try
            {
                _lib = NativeLibrary.Load(path);
            }
            catch
            {
                continue;
            }
            _parse = Marshal.GetDelegateForFunctionPointer<AvroParseDelegate>(
                NativeLibrary.GetExport(_lib, "avro_parse"));
            _free = Marshal.GetDelegateForFunctionPointer<AvroFreeDelegate>(
                NativeLibrary.GetExport(_lib, "avro_free"));
            ResolveDataPaths(Path.GetDirectoryName(Path.GetFullPath(path))!);
            return true;
        }
        return false;
    }

    static IEnumerable<string> CandidatePaths()
    {
        string appDir = AppContext.BaseDirectory;
        yield return Path.Combine(appDir, "parser_capi.dll");
        var dir = new DirectoryInfo(appDir);
        for (int i = 0; i < 10 && dir is not null; i++, dir = dir.Parent)
        {
            string local = Path.Combine(dir.FullName, "parser_capi.dll");
            if (File.Exists(local)) yield return local;
            string target = Path.Combine(dir.FullName, "target", "debug", "parser_capi.dll");
            if (File.Exists(target)) yield return target;
        }
    }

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

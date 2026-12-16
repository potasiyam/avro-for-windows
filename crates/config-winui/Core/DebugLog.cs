using System.IO;

namespace AvroKeyboardConfig.Core;

/// Diagnostics sink for %TEMP%\avro_cs_err.log - the settings-app twin of the
/// Rust sinks (tsf log.rs open_capped, config lib.rs probe()). Release-gate
/// #66 criterion 3 policy parity: OPT-IN via the HKCU `DebugLogging` value
/// (default NO - the same key the DLL and host read), so the sink stays silent
/// until Configure(true); truncate-on-open past ~1 MB, append otherwise;
/// best-effort (never throws - diagnostics cannot break the app); zero user
/// content by the CI log-gate contract (labels, HRESULTs, exception metadata -
/// never typed text).
public static class DebugLog
{
    /// Truncate-on-open ceiling (~1 MB) - mirrors MAX_LOG_BYTES on the Rust side.
    public const long MaxBytes = 1_000_000;

    // Process-wide gate: the startup thread configures it, UI/worker threads
    // read it. Default OFF - an absent value means no writes.
    static volatile bool _enabled;

    /// True when debug logging was opted in (HKCU DebugLogging=YES/TRUE/1).
    public static bool Enabled => _enabled;

    /// Set the gate once at startup from the shared settings hive.
    public static void Configure(bool enabled) => _enabled = enabled;

    /// Pure dialect twin of tsf/settings.rs debug_logging_from_getter:
    /// YES/TRUE/1 (trimmed, case-insensitive) enables; an absent key, NO or
    /// garbage keeps the sink silent.
    public static bool EnabledFromValue(string? raw) =>
        raw?.Trim().ToUpperInvariant() switch
        {
            "YES" or "TRUE" or "1" => true,
            _ => false,
        };

    /// `path` is injectable so tests never touch the real %TEMP% file.
    public static void Append(string text, string? prefix = null, string? path = null)
    {
        if (!_enabled) return;
        try
        {
            var target = path ?? Path.Combine(Path.GetTempPath(), "avro_cs_err.log");
            if (File.Exists(target) && new FileInfo(target).Length > MaxBytes)
                File.Delete(target);
            var tag = prefix is null ? "" : $" {prefix}:";
            File.AppendAllText(target, $"[{DateTime.Now:HH:mm:ss.fff}]{tag} {text}\n");
        }
        catch
        {
            // Best-effort by contract - swallow, same as the Rust sinks.
        }
    }
}

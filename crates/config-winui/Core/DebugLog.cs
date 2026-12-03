using System.IO;

namespace AvroKeyboardConfig.Core;

/// Diagnostics sink for %TEMP%\avro_cs_err.log - the settings-app twin of the
/// Rust sinks (tsf log.rs open_capped, config lib.rs probe()). Release-gate
/// #66 criterion 3 policy parity: truncate-on-open past ~1 MB, append
/// otherwise; best-effort (never throws - diagnostics cannot break the app);
/// zero user content by the CI log-gate contract (labels, HRESULTs, exception
/// metadata - never typed text).
public static class DebugLog
{
    /// Truncate-on-open ceiling (~1 MB) - mirrors MAX_LOG_BYTES on the Rust side.
    public const long MaxBytes = 1_000_000;

    /// `path` is injectable so tests never touch the real %TEMP% file.
    public static void Append(string text, string? prefix = null, string? path = null)
    {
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

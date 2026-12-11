using AvroKeyboardConfig.Core;
using System.ComponentModel;
using System.Diagnostics;

namespace AvroKeyboardConfig.Services;

/// <summary>
/// Self-service repair for a missing Windows App SDK runtime: the pinned
/// official installer, SHA-256 verified against <see cref="RuntimePinCatalog"/>,
/// run silently, then the app relaunches. Runs before WinUI exists, so every
/// surface here is Win32 (<see cref="Win32Dialog"/>); the URL stays visible (and
/// copyable) in every prompt so an offline user can install it later.
/// </summary>
public static class RuntimeRepair
{
    /// <summary>
    /// Prompt until the user installs the runtime, copies the download link, or
    /// closes. Returns 0 after a successful install (the app is relaunched), or
    /// the bootstrap HRESULT when the user gives up.
    /// </summary>
    public static int ShowAndRepair(int bootstrapHresult)
    {
        var pin = RuntimePinCatalog.Current;
        string? alert = null; // failure/copy note shown above the next prompt
        while (true)
        {
            int choice = Win32Dialog.Show(
                Title,
                alert ?? Strings.S("runtime_repair_title"),
                alert is null ? $"{Strings.S("runtime_repair_body")}\n\n{pin.Url}" : pin.Url,
                Strings.S("btn_install_now"),
                Strings.S("btn_copy_link"),
                Strings.S("btn_close"));
            alert = null;

            switch (choice)
            {
                case Win32Dialog.ButtonInstall:
                    switch (Install(pin, out string? failure))
                    {
                        case InstallOutcome.Installed:
                            Win32Dialog.ShowMessage(Title, Strings.S("runtime_installed"));
                            Relaunch();
                            return 0;
                        case InstallOutcome.Cancelled:
                            return bootstrapHresult;
                        default:
                            alert = failure;
                            break;
                    }
                    break;
                case Win32Dialog.ButtonCopyLink:
                    _ = Win32Dialog.CopyText(pin.Url);
                    alert = Strings.S("runtime_link_copied");
                    break;
                default:
                    return bootstrapHresult;
            }
        }
    }

    static string Title => Strings.S("app_title");

    // ---- install pipeline -------------------------------------------------

    enum InstallOutcome { Installed, Failed, Cancelled }

    static class WorkerResult
    {
        public const int Ok = 0;
        public const int HashMismatch = 1;
        public const int DownloadFailed = 2;
    }

    const int ElevationCancelled = 1223; // ERROR_CANCELLED from a declined UAC prompt

    static InstallOutcome Install(RuntimePin pin, out string? failure)
    {
        failure = null;
        // Unique per-run name: a second instance (or a stale file from an
        // earlier crashed run) cannot clobber or delete this download.
        string path = Path.Combine(Path.GetTempPath(), $"avro-{Guid.NewGuid():N}-{pin.Name}");

        int result = Win32Dialog.RunWithProgress(
            Title,
            Strings.S("runtime_install_progress"),
            Strings.S("btn_cancel"),
            ct => Download(pin, path, ct));

        if (result == Win32Dialog.WorkerCancelled)
        {
            TryDelete(path);
            return InstallOutcome.Cancelled;
        }
        if (result != WorkerResult.Ok)
        {
            TryDelete(path);
            failure = Strings.S("runtime_download_failed");
            return InstallOutcome.Failed;
        }

        try
        {
            // SECURITY: verify and execute the SAME open file object.
            // FileShare.Read denies write/delete/rename while the handle is
            // held, so nothing can swap the bytes between the hash check and
            // Process.Start (the previous code opened the path twice - a
            // verify-then-execute TOCTOU that escalated to admin code).
            using var file = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read);
            if (!RuntimeInstaller.VerifyStream(file, pin.Sha256))
            {
                failure = Strings.S("runtime_hash_failed");
                return InstallOutcome.Failed;
            }

            int exitCode = RunInstaller(path);
            if (exitCode == ElevationCancelled)
            {
                failure = Strings.S("runtime_install_cancelled");
                return InstallOutcome.Cancelled;
            }
            // 3010/1641: installed, reboot required - a SUCCESS code.
            if (exitCode != 0 && exitCode != 3010 && exitCode != 1641)
            {
                failure = string.Format(Strings.S("runtime_install_failed"), $"0x{exitCode:X8}");
                return InstallOutcome.Failed;
            }

            return InstallOutcome.Installed;
        }
        catch
        {
            failure = Strings.S("runtime_download_failed");
            return InstallOutcome.Failed;
        }
        finally
        {
            TryDelete(path);
        }
    }

    /// <summary>
    /// Download the pinned URL to <paramref name="path"/>. Verification is NOT
    /// done here: the caller hashes the file through the same handle it
    /// executes, so no writer can intervene.
    /// Returns a <see cref="WorkerResult"/> value.
    /// </summary>
    static int Download(RuntimePin pin, string path, CancellationToken ct)
        => DownloadAsync(pin, path, ct).GetAwaiter().GetResult();

    static async Task<int> DownloadAsync(RuntimePin pin, string path, CancellationToken ct)
    {
        // One budget for the whole transfer; the user's Cancel also wins.
        using var timeout = CancellationTokenSource.CreateLinkedTokenSource(ct);
        timeout.CancelAfter(TimeSpan.FromMinutes(10));
        var token = timeout.Token;
        try
        {
            using var http = new HttpClient { Timeout = Timeout.InfiniteTimeSpan };
            using var response = await http
                .GetAsync(pin.Url, HttpCompletionOption.ResponseHeadersRead, token)
                .ConfigureAwait(false);
            response.EnsureSuccessStatusCode();
            using var source = await response.Content.ReadAsStreamAsync(token).ConfigureAwait(false);
            using var target = File.Create(path);
            var buffer = new byte[81920];
            int read;
            while ((read = await source.ReadAsync(buffer, token).ConfigureAwait(false)) > 0)
                await target.WriteAsync(buffer.AsMemory(0, read), token).ConfigureAwait(false);
            return WorkerResult.Ok;
        }
        catch (OperationCanceledException)
        {
            return ct.IsCancellationRequested ? Win32Dialog.WorkerCancelled : WorkerResult.DownloadFailed;
        }
        catch
        {
            return WorkerResult.DownloadFailed;
        }
    }

    /// <summary>Run the verified installer silently; returns its exit code.</summary>
    static int RunInstaller(string path)
    {
        try
        {
            // UseShellExecute + runas: explicit elevation (UAC) - the repair
            // itself runs unelevated. A trusted working directory so the
            // elevated child never inherits a user-writable CWD.
            var psi = new ProcessStartInfo(path, "--quiet")
            {
                UseShellExecute = true,
                Verb = "runas",
                WorkingDirectory = Path.GetDirectoryName(Environment.ProcessPath) ?? AppContext.BaseDirectory,
            };
            using var process = Process.Start(psi);
            if (process is null) return -1;
            if (!process.WaitForExit(TimeSpan.FromMinutes(10)))
                return -2; // hung installer - reported as a failure, never a success
            return process.ExitCode;
        }
        catch (Win32Exception ex) when (ex.NativeErrorCode == ElevationCancelled)
        {
            return ElevationCancelled;
        }
        catch
        {
            return -1;
        }
    }

    static void Relaunch()
    {
        try
        {
            if (Environment.ProcessPath is { } exe)
                Process.Start(new ProcessStartInfo(exe) { UseShellExecute = true });
        }
        catch
        {
            // The runtime is installed; a manual relaunch works too.
        }
    }

    static void TryDelete(string path)
    {
        try
        {
            if (File.Exists(path)) File.Delete(path);
        }
        catch (IOException) { }
        catch (UnauthorizedAccessException) { }
    }
}

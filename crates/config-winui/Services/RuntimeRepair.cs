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
        string path = Path.Combine(Path.GetTempPath(), pin.Name);
        TryDelete(path);

        int result = Win32Dialog.RunWithProgress(
            Title,
            Strings.S("runtime_install_progress"),
            Strings.S("btn_cancel"),
            ct => DownloadAndCheck(pin, path, ct));

        if (result == Win32Dialog.WorkerCancelled)
        {
            TryDelete(path);
            return InstallOutcome.Cancelled;
        }
        if (result == WorkerResult.HashMismatch)
        {
            TryDelete(path);
            failure = Strings.S("runtime_hash_failed");
            return InstallOutcome.Failed;
        }
        if (result != WorkerResult.Ok)
        {
            TryDelete(path);
            failure = Strings.S("runtime_download_failed");
            return InstallOutcome.Failed;
        }

        int exitCode = RunInstaller(path);
        if (exitCode == ElevationCancelled)
        {
            failure = Strings.S("runtime_install_cancelled");
            return InstallOutcome.Cancelled;
        }
        if (exitCode != 0)
        {
            failure = string.Format(Strings.S("runtime_install_failed"), $"0x{exitCode:X8}");
            return InstallOutcome.Failed;
        }

        TryDelete(path);
        return InstallOutcome.Installed;
    }

    /// <summary>
    /// Download the pinned URL to <paramref name="path"/>, then verify the
    /// whole file against the pinned SHA-256 before it is ever executed.
    /// Returns a <see cref="WorkerResult"/> value.
    /// </summary>
    static int DownloadAndCheck(RuntimePin pin, string path, CancellationToken ct)
    {
        int downloaded = DownloadAsync(pin, path, ct).GetAwaiter().GetResult();
        if (downloaded != WorkerResult.Ok) return downloaded;
        try
        {
            return RuntimeInstaller.VerifyFile(path, pin.Sha256)
                ? WorkerResult.Ok
                : WorkerResult.HashMismatch;
        }
        catch
        {
            return WorkerResult.DownloadFailed;
        }
    }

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
            // UseShellExecute lets Windows show the UAC prompt if the runtime
            // installer asks for elevation - the repair cannot elevate itself.
            using var process = Process.Start(new ProcessStartInfo(path, "--quiet") { UseShellExecute = true });
            if (process is null) return -1;
            process.WaitForExit();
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

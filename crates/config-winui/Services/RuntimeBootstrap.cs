namespace AvroKeyboardConfig.Services;

/// <summary>
/// Probes the Windows App SDK runtime before any WinUI type is touched.
/// WindowsAppSdkBootstrapInitialize is off in the csproj, so this is a plain
/// return value - no bootstrapper dialog and no Environment.Exit - which lets
/// Program.Main route a missing runtime into <see cref="RuntimeRepair"/>.
/// </summary>
public static class RuntimeBootstrap
{
    /// <summary>
    /// True when the runtime is usable. On false, <paramref name="hresult"/> is
    /// the bootstrap failure code for the repair dialog.
    /// </summary>
    public static bool TryEnsure(out int hresult)
    {
#if WINAPPSDK_SELF_CONTAINED
        // Dev build: the Windows App SDK ships beside the exe, nothing to locate.
        hresult = 0;
        return true;
#else
        // Same version inputs the package's auto-initializer used, but with
        // InitializeOptions.None: no ShowUI, so a missing runtime is silent.
        try
        {
            var minVersion = new Microsoft.Windows.ApplicationModel.DynamicDependency.PackageVersion(
                Microsoft.WindowsAppSDK.Runtime.Version.UInt64);
            return Microsoft.Windows.ApplicationModel.DynamicDependency.Bootstrap.TryInitialize(
                Microsoft.WindowsAppSDK.Release.MajorMinor,
                Microsoft.WindowsAppSDK.Release.VersionTag,
                minVersion,
                Microsoft.Windows.ApplicationModel.DynamicDependency.Bootstrap.InitializeOptions.None,
                out hresult);
        }
        catch (Exception ex)
        {
            // Bootstrap DLL missing/blocked: treat as "runtime not usable" and
            // let the repair dialog explain it instead of crashing at startup.
            hresult = ex.HResult;
            return false;
        }
#endif
    }
}

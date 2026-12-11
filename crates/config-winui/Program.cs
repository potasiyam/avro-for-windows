using AvroKeyboardConfig.Services;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;

namespace AvroKeyboardConfig;

/// <summary>
/// Entry point, replacing the XAML-generated Main (DISABLE_XAML_GENERATED_MAIN).
/// The Windows App SDK package's own bootstrap module initializer is disabled
/// (WindowsAppSdkBootstrapInitialize=false in the csproj): it would show
/// Microsoft's Yes/No "install the Windows App SDK?" dialog and then
/// Environment.Exit on decline. Here a missing runtime instead becomes the
/// guided repair (pinned installer, SHA-256 verify, silent install, relaunch).
/// </summary>
public static class Program
{
    [STAThread]
    static int Main(string[] args)
    {
        if (!RuntimeBootstrap.TryEnsure(out int hresult))
            return RuntimeRepair.ShowAndRepair(hresult);

        RunXaml();
        return 0;
    }

    /// <summary>Same sequence as the generated Main (App.g.i.cs).</summary>
    static void RunXaml()
    {
        WinRT.ComWrappersSupport.InitializeComWrappers();
        Application.Start(_ =>
        {
            var context = new DispatcherQueueSynchronizationContext(DispatcherQueue.GetForCurrentThread());
            SynchronizationContext.SetSynchronizationContext(context);
            new App();
        });
    }
}

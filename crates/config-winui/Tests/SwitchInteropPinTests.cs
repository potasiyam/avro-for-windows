using AvroKeyboardConfig.Core;
using Xunit;

namespace AvroKeyboardConfig.Core.Tests;

/// SwitchInterop calls vtable slots by INDEX: a reordered interface silently
/// calls the wrong function with a mismatched signature (a draft that
/// renumbered once segfaulted the host). The numbers come from the
/// ITfInputProcessorProfileMgr order in msctf.idl - they are pinned here so
/// a "cleanup" that renumbers them fails a test instead of the user's session.
public class SwitchInteropPinTests
{
    [Fact]
    public void Vtable_slots_match_the_documented_itf_interface_order()
    {
        Assert.Equal(3, SwitchInterop.SlotActivateProfile);
        Assert.Equal(10, SwitchInterop.SlotGetActiveProfile);
        Assert.Equal(17, SwitchInterop.SlotEnableLanguageProfile);
        Assert.Equal(18, SwitchInterop.SlotIsEnabledLanguageProfile);
    }
}

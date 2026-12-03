# Third-party notices — AvroKeyboardConfig (the WinUI 3 settings app)

Notices for the NuGet dependencies the settings app **distributes** (dev-only
packages — build tools, test runners — are not redistributed and are not
listed). The app is **not yet packaged into the MSI** (see `crates/config-winui/README.md`
and the packaging note in the repo-root `LICENSE.md`); when the packaging pass
ships it, this file must be installed beside `AvroKeyboardConfig.exe` and the
WindowsAppSDK license terms presented at install (its package sets
`requireLicenseAcceptance=true`).

Packages are pinned with floating versions in `AvroKeyboardConfig.csproj`
(`1.8.*`, `8.2.*`, `10.0.26100.*`); the license facts below were verified
against the license files inside the resolved packages themselves (not from
registry metadata).

## Microsoft.WindowsAppSDK (1.8) — Microsoft Software License Terms

The **NuGet binary package** ships under the *Microsoft Software License
Terms — Microsoft Windows App SDK* (the package's own `license.txt`,
declared `<license type="file">license.txt</license>` in its nuspec, with
`requireLicenseAcceptance=true`). It is **not an open-source license**: use
rights are "install and use … solely for use on Windows". The **source
repository** (https://github.com/microsoft/windowsappsdk) is MIT-licensed —
that covers reading and building the source, not redistribution of the
binaries.

When the app ships, the package's `license.txt` (Microsoft Software License
Terms) must be reproduced/presented alongside it. Until then the app is not
distributed and no further obligation applies.

## CommunityToolkit.WinUI.Controls.SettingsControls (8.2) — MIT

Copyright © .NET Foundation and Contributors. All rights reserved.

Verified from the package's own `License.md`
(`communitytoolkit.winui.controls.settingscontrols/8.2.251219/License.md`).

```
MIT License (MIT)

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the “Software”), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in
all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED *AS IS*, WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NON-INFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
THE SOFTWARE.
```

## Microsoft.Windows.SDK.BuildTools (10.0.26100) — dev-time only, NOT distributed

Build tooling consumed at compile time (its `licenseUrl` resolves to the
Windows SDK license terms). No part of this package is copied into the
app's output; it is listed here only to state why no redistribution notice
obligation attaches to it.

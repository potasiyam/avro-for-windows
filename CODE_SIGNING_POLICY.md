# Code Signing Policy

**Project:** Avro Keyboard for Windows (Bangla phonetic IME)
**Repository:** https://github.com/potasiyam/avro-for-windows
**License:** MPL-2.0
**Maintainer:** Tanbin Islam Siyam

## What is signed

Release artifacts published on this repository's GitHub Releases page:
the MSI installer (`AvroKeyboard-<version>.msi`) and the PE binaries it contains
(TSF text service DLL, tray host, settings app).

Code signing is provided through the **SignPath Foundation** open-source program.
The signing certificate is issued to SignPath Foundation, which acts as the
publisher of this project's signed releases.

## How releases are built and signed

- Releases are built exclusively by GitHub Actions (`.github/workflows/release.yml`)
  on GitHub-hosted runners, from a tagged commit in this repository.
- The build is fully automated; no binaries are built or signed on desktops.
- Every signing request is manually approved by the maintainer (approver role)
  before SignPath signs it.
- All team members use multi-factor authentication for GitHub and SignPath access.

## Roles

- **Author / Approver:** Tanbin Islam Siyam (sole maintainer)

## How users verify a download

```powershell
# Signature
Get-AuthenticodeSignature .\AvroKeyboard-<version>.msi | Format-List

# Checksum (the .sha256 file is published next to the MSI)
Get-FileHash .\AvroKeyboard-<version>.msi -Algorithm SHA256
```

The published SHA-256 sidecar guards against download corruption and
tampering with a single artifact; it does not protect against compromise of
the release itself, because the artifact and its hash come from the same
release. It also does not stop a man in the middle: the sidecar is fetched
from the same host over a separate connection, so anyone who can alter the
bundle in transit can alter the sidecar too. TLS is what stops the man in
the middle. Authenticode signature verification is the user-verification
path once release signing exists.

## Reporting a problem

If you believe a signed release was not produced by this project's build,
open an issue at https://github.com/potasiyam/avro-for-windows/issues

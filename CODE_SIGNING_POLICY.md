# Code Signing Policy

**Project:** Avro Keyboard for Windows (Bangla phonetic IME)
**Repository:** https://github.com/potasiyam/avro-for-windows
**License:** MPL-2.0
**Maintainer:** Tanbin Islam Siyam

## What is signed

Release artifacts published on this repository's GitHub Releases page:
the MSI installer (`AvroKeyboard-<version>.msi`) and the PE binaries it contains
(TSF text service DLL, tray host, settings app).

Code signing is **not yet in place**: release binaries are unsigned and
SmartScreen warns on first download. When signing lands, the certificate will
be issued to this project directly (a paid OSS code-signing certificate); the
project does not sign through a third-party signing service.

## How releases are built

- Releases are built exclusively by GitHub Actions (`.github/workflows/release.yml`)
  on GitHub-hosted runners, from a tagged commit in this repository.
- The build is fully automated; no binaries are built or signed on desktops.
- Any signing key will live only in GitHub Actions secrets and is never
  exported to a developer machine.
- Every signing step, once it exists, is gated on a manual approval by the
  maintainer.

## Roles

- **Author / Approver:** Tanbin Islam Siyam (sole maintainer)

## How users verify a download

```powershell
# Signature (meaningful once release signing exists - today it reports NotSigned)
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

# Release signing and packaging

## Publishing a version

Push a `v*` version tag or run `Release` manually from the default branch with the release version. The workflow builds and publishes the official GitHub Release. It runs a CLI self-check on the release binaries and verifies the packages and their checksums before upload. Run workspace regression tests separately before releasing.

## macOS signing and notarization

To publish Apple notarized macOS packages, configure a Developer ID Application certificate and an App Store Connect API key in these repository or organization GitHub Actions secrets:

- `MACOS_CERTIFICATE_P12_BASE64`: base64-encoded PKCS#12 export containing the Developer ID Application certificate and private key.
- `MACOS_CERTIFICATE_PASSWORD`: password used when exporting that PKCS#12 file.
- `APPLE_API_KEY_ID`: App Store Connect API key ID.
- `APPLE_API_ISSUER_ID`: App Store Connect issuer ID.
- `APPLE_API_PRIVATE_KEY`: contents of the matching `.p8` private key.

When all five secrets are present, the workflow imports the certificate, signs the application and bundled command-line tools with the Hardened Runtime and a secure timestamp, submits the application and DMG with `notarytool`, and validates both stapled tickets. If credentials are incomplete, it produces an ad-hoc signed app and labels the macOS downloads as unnotarized in the release notes. macOS may require manual approval to open that build. Both paths mount the DMG and verify that it contains a signed app and the shortcut to Applications.

Do not commit certificates, private keys, passwords, or exported keychain files. Rotate the signing certificate and API key through the Apple developer account if they are exposed.

## Linux packages

The native Linux release runners build `.deb` packages with `dpkg-deb` and `.rpm` packages with `rpmbuild`. Each package installs Tomato under `/opt/tomato`, provides `tomato` and `tomato-cli` commands in `/usr/bin`, registers a desktop entry, and includes a SHA-256 sidecar. The Debian package derives shared-library dependencies from its ELF executables; RPM's dependency generator records its native requirements.

## Published assets

The release workflow verifies each platform archive, installer, and checksum before publication. Linux x64 and ARM64 receive ZIP, tar.gz, DEB, and RPM assets. macOS Intel and Apple Silicon receive ZIP, tar.gz, and drag-to-Applications DMG assets. Windows x64 receives ZIP, tar.gz, and the setup executable. `SHA256SUMS.txt` covers every downloadable package.

Download `macos-x64` for Intel or `macos-arm64` for Apple Silicon. The macOS portable archives contain `Tomato.app`, a `tomato` launcher for the app, and `tomato-cli` with its runtime libraries. The DMG installs the desktop app. The app carries its licenses, attribution, and the corresponding upstream ODBC runtime sources under `Contents/Resources/Notices`. The workflow verifies the Mach-O architecture of each executable and dylib in both portable archive formats.

The published v1.0.8 Intel build requires macOS 15 or later because its bundled `libltdl.7.dylib` declares macOS 15.0 as the minimum deployment version.

To retry an unpublished version with updated workflow code, run `Release` on the default branch with the existing tag, or push a `codex/release/v<version>` branch from the updated default branch. Both build the commit pinned by the existing tag.

To recover existing artifacts without rebuilding, push `codex/release/from-<run-id>/v<version>`. The source run must be a completed `Release` from this repository, triggered either by that tag or by `codex/release/v<version>` at a commit whose first parent is the tagged commit. Publication requires complete packages for Windows, both Linux architectures, and both macOS architectures, including when recovering existing artifacts.

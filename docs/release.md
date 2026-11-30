# Release signing and packaging

## macOS signing and notarization

Public macOS releases require an Apple Developer ID Application certificate and an App Store Connect API key authorized for notarization. Configure these repository or organization GitHub Actions secrets before running `Publish Release`:

- `MACOS_CERTIFICATE_P12_BASE64`: base64-encoded PKCS#12 export containing the Developer ID Application certificate and private key.
- `MACOS_CERTIFICATE_PASSWORD`: password used when exporting that PKCS#12 file.
- `APPLE_API_KEY_ID`: App Store Connect API key ID.
- `APPLE_API_ISSUER_ID`: App Store Connect issuer ID.
- `APPLE_API_PRIVATE_KEY`: contents of the matching `.p8` private key.

The workflow imports the certificate into a temporary runner keychain, signs the application and bundled command-line tools with the Hardened Runtime and a secure timestamp, submits the application and DMG with `notarytool`, and staples Apple's accepted tickets to the application and disk image. Release verification mounts the DMG, checks the drag-to-Applications shortcut, verifies the signature, and validates both stapled tickets. Local package builds without those credentials remain ad-hoc signed for development; the release workflow fails with the missing secret names rather than publishing that fallback.

Do not commit certificates, private keys, passwords, or exported keychain files. Rotate the signing certificate and API key through the Apple developer account if they are exposed.

## Linux packages

The native Linux release runners build `.deb` packages with `dpkg-deb` and `.rpm` packages with `rpmbuild`. Each package installs Tomato under `/opt/tomato`, provides `tomato` and `tomato-cli` commands in `/usr/bin`, registers a desktop entry, and includes a SHA-256 sidecar. The Debian package derives shared-library dependencies from its ELF executables; RPM's dependency generator records its native requirements.

## Published assets

The release workflow verifies each platform archive, installer, and checksum before publication. Linux x64 and ARM64 receive ZIP, tar.gz, DEB, and RPM assets. macOS Intel and Apple Silicon receive ZIP, tar.gz, and notarized drag-to-Applications DMG assets. Windows x64 receives ZIP, tar.gz, and the setup executable. `SHA256SUMS.txt` covers every downloadable package.

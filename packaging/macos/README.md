# Build and sign Rubylight for macOS

Use an Apple silicon Mac with Xcode command line tools, the repository Rust toolchain, Node 24 and Python 3.11 or newer. From the repository root run

```sh
(cd rust/web && npm ci && RUBYLIGHT_TARGET=macos npm run build)
python3 tools/dev.py cargo -- build --locked --release -p butterpollo --bin butterpollo
bash packaging/macos/opus.sh "$HOME/Library/Caches/rubylight-opus"
python3 packaging/macos/package.py --binary <printed-target>/release/butterpollo \
  --prefix "$HOME/Library/Caches/rubylight-opus" --version 8.2.1
```

Substitute the Cargo workspace version. Opus is loaded at runtime. Build it from pinned source because Homebrew bottles may require a newer system. The app checks every Mach-O deployment target against macOS 13, the first version with ScreenCaptureKit audio. The app ships with the macOS console, licences, and all non-system libraries. Use `python3 -m unittest discover -s packaging/macos` for the signing and packaging checks. The workflow's test mode runs these and produces a real ad hoc disk image with a separate development identifier. No signing secrets are needed. The image is for testing only.

## One signing identity for public releases

1. On a private offline Mac, run `bash packaging/macos/make-certificate.sh /path/outside/repo/Rubylight.p12` **once**. Use a long random password. Record the printed certificate SHA-256 fingerprint separately. Keep two encrypted backups of the file in different places and store its password in a password manager. Verify that a backup imports with the same fingerprint. Never commit the file or password. Losing this key cuts off authenticated updates and requires players to grant access again. Anyone with the key can publish software that looks like this app to macOS.
2. Protect the GitHub environment `macos-host-release` with a required reviewer and restrict it to main. Store the base64 encoding of the encrypted file as `MACOS_CERTIFICATE_P12` and its password as `MACOS_CERTIFICATE_PASSWORD`. Leave all notary secrets unset. Run **macOS host** on the approved main commit with **release** enabled. Missing credentials fail the job. No certificate is installed on players' Macs.
3. Download the signed artifact for that commit and verify its checksum with `shasum -a 256 -c *.sha256`. Compare the certificate fingerprint extracted with `codesign -d --extract-certificates Rubylight.app` and `shasum -a 256 codesign0` with the offline record. Check `codesign -d -r- Rubylight.app` for **both** the bundle identifier and leaf certificate. On the first release, try a browser download on a separate Mac user account. Check the [player steps](../../docs/macos.md), allow only Screen Recording, then check Watch only. Repeat with Accessibility and a second signed version. Confirm grants survive and the first version is available for rollback.
4. After release approval, attach the DMG and its .sha256 file together to the existing matching GitHub release. These files are independent of Windows and Linux signing. For the latest stable release, run `python3 rust/release/publish_homebrew.py v8.2.1` from the repository root, substituting the published tag. Add `--dry-run` to print the verified cask only. The command uses your existing GitHub CLI login and Git identity, checks both downloads against GitHub’s asset digests and each other, and pushes only `Casks/rubylight.rb` to `RamazanKara/homebrew-tap`. The build workflow publishes nothing.

The certificate is self-signed. It proves continuity with an installation the player chose to trust. It gives no Apple assurance of who made the first download or whether Apple scanned it. The designated requirement uses the certificate hash format required by codesign. The updater separately compares the complete leaf certificates after strict code verification and requires the shared updater's GitHub origin, size and SHA-256 checks.

## Moving to Developer ID later

Keep the original signing key. Register the same app ID. Obtain a **Developer ID Application** certificate and private key, and an App Store Connect team API key with notarization access. In the protected environment replace the P12 and password with the new identity. Add `MACOS_NOTARY_KEY_P8` (base64 of the .p8 file), `MACOS_NOTARY_KEY_ID` and `MACOS_NOTARY_ISSUER`. This selects hardened runtime and notarization with stapling of both app and image. No runtime exceptions are requested.

Before the first change of signer, authorize the Apple team offline using the **old** key. Substitute the actual ten-character team ID. The signed message has no trailing newline.

```sh
printf '%s' "io.github.ramazankara.rubylight:DeveloperID:$TEAM_ID" |
  openssl dgst -sha256 -sign /path/to/old-encrypted-key.pem | base64
```

An encrypted PEM key can be exported offline with `openssl pkcs12 -in Rubylight.p12 -nocerts -out old-encrypted-key.pem`. Store the base64 signature in `MACOS_TRANSITION_SIGNATURE` and include it on every Developer ID release that accepts upgrades from the original identity. Announce the one-time permission reset in the release notes. The old app requires that proof, Apple's Developer ID chain, the same bundle ID and Gatekeeper assessment. Later updates use the installed Apple Team ID. No team ID is compiled into the updater.

Apple documents [Persistent Content Capture](https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.developer.persistent-content-capture) for VNC apps. Rubylight uses Moonlight. Approval is uncertain. Ask Apple through the request form linked there, describing unattended remote desktop streaming, the bundle ID and how pairing and consent work. If approved, follow Apple's provisioning instructions for the actual capture executable and verify signed entitlements and real-device behavior before enabling it. This build makes no such claim or request.

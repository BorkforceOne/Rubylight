#!/bin/bash
# Called only by the protected release job. Use a disposable keychain on a fresh runner.
set -euo pipefail
umask 077
work=$(mktemp -d)
keychain="$work/signing.keychain-db"
password=$(openssl rand -hex 32)
trap 'security delete-keychain "$keychain" || true; rm -rf "$work"' EXIT
printf %s "$MACOS_CERTIFICATE_P12" | base64 -D > "$work/application.p12"
printf %s "$MACOS_NOTARY_KEY_P8" | base64 -D > "$work/key.p8"
security create-keychain -p "$password" "$keychain"
security set-keychain-settings -lut 7200 "$keychain"
security unlock-keychain -p "$password" "$keychain"
security list-keychains -d user -s "$keychain"
security import "$work/application.p12" -k "$keychain" -P "$MACOS_CERTIFICATE_PASSWORD" -T /usr/bin/codesign
security set-key-partition-list -S apple-tool:,apple: -s -k "$password" "$keychain" >/dev/null
identity=$(security find-identity -v -p codesigning "$keychain" | awk '/"Developer ID Application: / {print $2}')
[[ "$identity" =~ ^[0-9A-F]{40}$ ]] || { echo "Expected one Developer ID Application identity" >&2; exit 1; }
xcrun notarytool store-credentials rubylight --keychain "$keychain" --key "$work/key.p8" \
    --key-id "$MACOS_NOTARY_KEY_ID" --issuer "$MACOS_NOTARY_ISSUER"
security default-keychain -d user -s "$keychain"
python3 packaging/macos/package.py "$@" --identity "$identity" --profile rubylight

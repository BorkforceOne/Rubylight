#!/bin/bash
# Use a disposable keychain. A release must have a signing identity.
set -euo pipefail
umask 077
: "${MACOS_CERTIFICATE_P12:?Missing certificate}" "${MACOS_CERTIFICATE_PASSWORD:?Missing password}"
work=$(mktemp -d)
keychain="$work/signing.keychain-db"
password=$(openssl rand -hex 32)
trap 'security delete-keychain "$keychain" || true; rm -rf "$work"' EXIT
printf %s "$MACOS_CERTIFICATE_P12" | base64 -D > "$work/application.p12"
security create-keychain -p "$password" "$keychain"
security set-keychain-settings -lut 7200 "$keychain"
security unlock-keychain -p "$password" "$keychain"
security import "$work/application.p12" -k "$keychain" -P "$MACOS_CERTIFICATE_PASSWORD" -T /usr/bin/codesign
security set-key-partition-list -S apple-tool:,apple: -s -k "$password" "$keychain" >/dev/null
# codesign searches only listed keychains. Deleting ours removes its temporary entry.
python3 - "$keychain" <<'PY'
import shlex, subprocess, sys
command = ["security", "list-keychains", "-d", "user"]
keys = shlex.split(subprocess.check_output(command, text=True))
if sys.argv[1] not in keys:
    subprocess.run([*command, "-s", *keys, sys.argv[1]], check=True)
PY
options=()
if [[ -n "${MACOS_NOTARY_KEY_P8:-}" ]]; then
    identity=$(security find-identity -v -p codesigning "$keychain" | awk '/"Developer ID Application: / {print $2}')
    printf %s "$MACOS_NOTARY_KEY_P8" | base64 -D > "$work/key.p8"
    xcrun notarytool store-credentials rubylight --key "$work/key.p8" \
        --key-id "$MACOS_NOTARY_KEY_ID" --issuer "$MACOS_NOTARY_ISSUER"
    options+=(--profile rubylight)
else
    identity=$(security find-identity "$keychain" | awk '/"Rubylight Host Signing"/ {print $2; exit}')
    options+=(--self-signed)
fi
[[ "$identity" =~ ^[0-9A-F]{40}$ ]] || { echo "Expected one host signing identity" >&2; exit 1; }
unset MACOS_CERTIFICATE_P12 MACOS_CERTIFICATE_PASSWORD MACOS_NOTARY_KEY_P8
umask 022
python3 packaging/macos/package.py "$@" --identity "$identity" "${options[@]}"

#!/bin/bash
# Run once, offline. Keep the encrypted result outside any checkout and back it up.
set -euo pipefail
umask 077
out=${1:?Pass a new .p12 path outside the repository}
[[ ! -e "$out" && ! -L "$out" ]] || { echo "Refusing to overwrite an existing identity" >&2; exit 1; }
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
if [[ -z "${MACOS_CERTIFICATE_PASSWORD:-}" ]]; then
    read -rs -p "Password for the encrypted signing identity: " MACOS_CERTIFICATE_PASSWORD
    echo
    export MACOS_CERTIFICATE_PASSWORD
fi
[[ -n "$MACOS_CERTIFICATE_PASSWORD" ]] || exit 1
cat > "$work/identity.cnf" <<'CONF'
[req]
distinguished_name=subject
x509_extensions=extensions
prompt=no
[subject]
CN=Rubylight Host Signing
[extensions]
basicConstraints=critical,CA:FALSE
keyUsage=critical,digitalSignature
extendedKeyUsage=critical,codeSigning
CONF
/usr/bin/openssl req -x509 -newkey rsa:3072 -nodes -days 7300 -sha256 -config "$work/identity.cnf" \
    -keyout "$work/key.pem" -out "$work/certificate.pem"
/usr/bin/openssl pkcs12 -export -in "$work/certificate.pem" -inkey "$work/key.pem" \
    -passout env:MACOS_CERTIFICATE_PASSWORD -out "$out"
/usr/bin/openssl x509 -in "$work/certificate.pem" -noout -fingerprint -sha256

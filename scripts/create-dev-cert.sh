#!/usr/bin/env bash
# Create (if missing) a local self-signed code-signing certificate in the user's
# login keychain so macOS TCC (Accessibility / Input Monitoring) binds to a
# stable certificate identity instead of a changing ad-hoc CDHash.
#
# Usage:
#   ./scripts/create-dev-cert.sh [identity_name]

set -euo pipefail

IDENTITY="${1:-AltTab Rust Dev}"
KEYCHAIN="${HOME}/Library/Keychains/login.keychain-db"

if security find-identity -v -p codesigning "${KEYCHAIN}" 2>/dev/null | grep -Fq "\"${IDENTITY}\""; then
    echo "Code-signing identity '${IDENTITY}' already exists."
    exit 0
fi

TMP_DIR="$(mktemp -d)"
trap 'rm -rf "${TMP_DIR}"' EXIT

CONF="${TMP_DIR}/cert.conf"
KEY="${TMP_DIR}/key.pem"
CERT="${TMP_DIR}/cert.pem"
P12="${TMP_DIR}/cert.p12"
PASS="alttab-dev-import"

cat > "${CONF}" <<EOF
[req]
default_bits       = 2048
prompt             = no
default_md         = sha256
distinguished_name = dn
x509_extensions    = v3_codesign

[dn]
CN = ${IDENTITY}

[v3_codesign]
basicConstraints = critical,CA:FALSE
keyUsage         = critical,digitalSignature
extendedKeyUsage = critical,codeSigning
EOF

openssl req -x509 -newkey rsa:2048 -nodes \
    -keyout "${KEY}" -out "${CERT}" \
    -days 3650 -config "${CONF}" >/dev/null 2>&1

openssl pkcs12 -export -legacy \
    -out "${P12}" -inkey "${KEY}" -in "${CERT}" \
    -passout "pass:${PASS}" >/dev/null 2>&1 || \
openssl pkcs12 -export \
    -out "${P12}" -inkey "${KEY}" -in "${CERT}" \
    -passout "pass:${PASS}" >/dev/null 2>&1

security import "${P12}" -k "${KEYCHAIN}" -P "${PASS}" -T /usr/bin/codesign
security add-trusted-cert -d -r trustRoot -k "${KEYCHAIN}" "${CERT}"

echo "Created and trusted local code-signing identity '${IDENTITY}'."

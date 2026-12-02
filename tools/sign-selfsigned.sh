#!/usr/bin/env bash
# Signs the exe on Linux with osslsigncode and the self-signed certificate used for releases.
# Usage: tools/sign-selfsigned.sh <in.exe> <out.exe> <key.pem> <cert.pem>
# The private key never goes into a release or the source zip.
set -euo pipefail
in="${1:?in.exe}" out="${2:?out.exe}" key="${3:?key.pem}" cert="${4:?cert.pem}"
ts="${TSA_URL:-https://timestamp.sectigo.com}"
args=(sign -h sha256 -n "Windows Toolbox" -certs "$cert" -key "$key" -in "$in" -out "$out")
if osslsigncode "${args[@]}" -ts "$ts"; then
    echo "signed with RFC 3161 timestamp from $ts"
else
    echo "timestamp server unreachable; signing without a timestamp" >&2
    rm -f "$out"
    osslsigncode "${args[@]}"
fi
osslsigncode verify -CAfile "$cert" -in "$out"

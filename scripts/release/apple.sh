#!/bin/bash
# Only run in a fresh macOS Actions VM, inside the macos-signing environment.
# Only fixed messages may reach the public job log, even on failure.
set +x
exec 3>&1 >/dev/null 2>&1
set -euo pipefail
stage="initialization"
export -n APPLE_CERTIFICATE APPLE_CERTIFICATE_PASSWORD APPLE_API_KEY_P8 APPLE_API_KEY APPLE_API_ISSUER
umask 077
work=$(mktemp -d "${RUNNER_TEMP:?}/weirdo-sign.XXXXXXXX")
keychain="$work/release.keychain-db"
cleanup() {
    result=$?
    if (( result != 0 )); then
        echo "Failed during $stage. Tool output was suppressed." >&3
    fi
    security delete-keychain "$keychain" >/dev/null 2>&1 || true
    rm -rf "$work"
}
trap cleanup EXIT
stage="certificate decoding"
password=$(openssl rand -hex 32)
printf %s "${APPLE_CERTIFICATE:?}" | base64 -D > "$work/identity.p12"
stage="API key decoding"
printf '%s\n' "${APPLE_API_KEY_P8:?}" > "$work/AuthKey.p8"
unset APPLE_CERTIFICATE APPLE_API_KEY_P8
openssl pkey -in "$work/AuthKey.p8" -noout -passin pass:
stage="certificate and private key import"
security create-keychain -p "$password" "$keychain"
security set-keychain-settings -lut 7200 "$keychain"
security unlock-keychain -p "$password" "$keychain"
security import "$work/identity.p12" -k "$keychain" -P "${APPLE_CERTIFICATE_PASSWORD:?}" -T /usr/bin/codesign
unset APPLE_CERTIFICATE_PASSWORD
rm "$work/identity.p12"
security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$password" "$keychain" >/dev/null
unset password
security list-keychains -d user -s "$keychain" "$HOME/Library/Keychains/login.keychain-db"
stage="Developer ID Application identity validation"
identity=$(security find-identity -v -p codesigning "$keychain" | awk '/"Developer ID Application: / {print $2}')
[[ "$identity" =~ ^[A-F0-9a-f]{40}$ ]] || {
    echo "Export exactly one valid Developer ID Application identity with its private key." >&2
    exit 1
}
auth=(--key "$work/AuthKey.p8" --key-id "${APPLE_API_KEY:?}" --issuer "${APPLE_API_ISSUER:?}")
sign() {
    codesign --force --keychain "$keychain" --sign "$identity" --options runtime --timestamp "$@"
    codesign --verify --strict --verbose=2 "${!#}"
}
case "$1" in
    check)
        # Exercise private key access without distributing or submitting anything.
        printf 'int main(void) {return 0;}\n' | xcrun clang -x c - -o "$work/check"
        stage="timestamped test signature"
        sign --identifier net.weirdware.check "$work/check"
        echo "Developer ID signing passed." >&3
        stage="Notary API authentication"
        xcrun notarytool history "${auth[@]}" --output-format json >/dev/null
        echo "Notary API authentication passed." >&3
        ;;
    *) exit 2 ;;
esac

#!/bin/bash
# Only run in a fresh macOS Actions VM, inside the macos-signing environment.
set -euo pipefail
umask 077
work=$(mktemp -d "${RUNNER_TEMP:?}/weirdo-sign.XXXXXXXX")
keychain="$work/release.keychain-db"
cleanup() {
    security delete-keychain "$keychain" >/dev/null 2>&1 || true
    rm -rf "$work"
}
trap cleanup EXIT
password=$(openssl rand -hex 32)
printf %s "${APPLE_CERTIFICATE:?}" | base64 -D > "$work/identity.p12"
printf '%s\n' "${APPLE_API_KEY_P8:?}" > "$work/AuthKey.p8"
unset APPLE_CERTIFICATE APPLE_API_KEY_P8
openssl pkey -in "$work/AuthKey.p8" -noout -passin pass:
security create-keychain -p "$password" "$keychain"
security set-keychain-settings -lut 7200 "$keychain"
security unlock-keychain -p "$password" "$keychain"
security import "$work/identity.p12" -k "$keychain" -P "${APPLE_CERTIFICATE_PASSWORD:?}" -T /usr/bin/codesign
unset APPLE_CERTIFICATE_PASSWORD
rm "$work/identity.p12"
security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$password" "$keychain" >/dev/null
unset password
security list-keychains -d user -s "$keychain" "$HOME/Library/Keychains/login.keychain-db"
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
        sign --identifier net.weirdware.check "$work/check"
        codesign -dv "$work/check" 2>&1 | grep '^Authority=Developer ID Application:'
        xcrun notarytool history "${auth[@]}" --output-format json >/dev/null
        echo "Developer ID signing and Notary API authentication succeeded."
        ;;
    *) exit 2 ;;
esac

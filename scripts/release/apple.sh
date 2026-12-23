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
notarize() {
    stage="Apple notarization"
    xcrun notarytool submit "$1" "${auth[@]}" --wait --timeout 40m --output-format json > "$work/result.json"
    [[ $(plutil -extract status raw "$work/result.json") == Accepted ]]
    echo "Apple accepted the submission." >&3
}
package() {
    COPYFILE_DISABLE=1 tar --no-xattrs --no-acls --uid 0 --gid 0 -cJf "$out/$1.tar.xz" "$1"
}
sign_candidates() {
    local product=$1 arch target app bin root name archive
    # The keychain and submission stay inside the private 0700 directory.
    umask 022
    out="$PWD/signed"
    mkdir "$out"
    for arch in aarch64 x86_64; do
        target="$arch-apple-darwin"
        stage="signing $target"
        (
            cd "candidates/$target"
            if [[ $product == downloads ]]; then
                app=Weirdware.app
                bin="$app/Contents/MacOS"
                sign --identifier net.weirdware.weirdo "$bin/weirdo"
                sign --identifier net.weirdware.mcp "$bin/weirdware-mcp"
                sign "$app"
                codesign --verify --deep --strict "$app"
                root="weirdo-$(plutil -extract CFBundleShortVersionString raw "$app/Contents/Info.plist")-$target"
                mkdir "$root"
                cp "$bin/weirdo" ../../LICENSE-{MIT,APACHE} "$root/"
                # Submit the standalone CLI alongside the app using these exact bytes.
                mkdir -p "$work/submit/$arch"
                ditto "$app" "$work/submit/$arch/$app"
                cp "$root/weirdo" "$work/submit/$arch/"
            else
                archive=("$product"-*-"$target".tar.xz)
                root=${archive%.tar.xz}
                name=ag32-fabric
                if [[ $product == ag32-openocd ]]; then name=openocd; fi
                sign --identifier "net.weirdware.$name" "$root/bin/$name"
                mkdir -p "$work/submit/$arch"
                cp "$root/bin/$name" "$work/submit/$arch/"
            fi
            package "$root"
        )
    done
    ditto -c -k "$work/submit" "$work/submission.zip"
    notarize "$work/submission.zip"
    if [[ $product == downloads ]]; then
        for arch in aarch64 x86_64; do
            stage="stapling and assessing $arch"
            app="candidates/$arch-apple-darwin/Weirdware.app"
            xcrun stapler staple "$app"
            xcrun stapler validate "$app"
            spctl --assess --type execute "$app"
            version=$(plutil -extract CFBundleShortVersionString raw "$app/Contents/Info.plist")
            stem="$out/Weirdware-$version-$arch-apple-darwin"
            ditto -c -k --keepParent "$app" "$stem.zip"
            COPYFILE_DISABLE=1 tar --no-xattrs --no-acls --uid 0 --gid 0 -czf "$stem.app.tar.gz" -C "$(dirname "$app")" Weirdware.app
        done
    fi
    stage="checksums"
    cd "$out"
    for archive in *; do shasum -a 256 "$archive" > "$archive.sha256"; done
    echo "Signed archives verified." >&3
}
case "$1" in
    ag32-fabric|ag32-openocd|downloads) sign_candidates "$1" ;;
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

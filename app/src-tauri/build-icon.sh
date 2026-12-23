#!/bin/sh
set -eu

cd "$(dirname "$0")"
out="$PWD/gen/icons"
mkdir -p "$out"
xcrun actool --compile "$out" --platform macosx --target-device mac \
  --minimum-deployment-target 13.0 --app-icon AppIcon \
  --output-format human-readable-text --output-partial-info-plist "$out/Info.plist" \
  "$PWD/icons/AppIcon.icon"

# actool can return success with a truncated catalog when the disk fills up.
xcrun assetutil --info "$out/Assets.car" > "$out/catalog.json"
grep -q "Icon Image" "$out/catalog.json"

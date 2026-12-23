#!/bin/bash
# Compare the served entry points to this run's builds, including the offline cache manifest.
set -euo pipefail
cd "$(dirname "$0")/.."
check() {
    local site=$1 file=$2
    curl --fail --silent --show-error --compressed --max-time 20 \
        "https://$site.weirdware.net/${file%index.html}" | cmp -s - "$site/dist/$file"
}
for attempt in {1..15}; do
    if check app index.html && check app offline.js && check app manifest.json &&
        check docs index.html && check docs boards/chiare/index.html &&
        curl --fail --silent --show-error --compressed --max-time 20 \
            https://app.weirdware.net/api/openapi.json |
            jq -e '.info.title == "Weirdware IDE" and (.paths | length > 0)' >/dev/null; then
        echo "Both sites match the production builds and the IDE API is responding."
        exit 0
    fi
    sleep 8
done
echo "Production did not converge on the expected builds. Check Cloudflare deployments." >&2
exit 1

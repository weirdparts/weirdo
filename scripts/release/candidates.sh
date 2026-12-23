#!/bin/bash
# Download only macOS candidates from successful main builds in this repository.
# No signing secrets are available to this step.
set -euo pipefail
case "$PRODUCT" in
    ag32-fabric|ag32-openocd|downloads) ;;
    *) exit 2 ;;
esac
[[ "$BUILD_ID" =~ ^[0-9]+$ ]]
gh api "repos/$GITHUB_REPOSITORY/actions/runs/$BUILD_ID" |
    jq -e --arg path ".github/workflows/$PRODUCT.yml" --arg repo "$GITHUB_REPOSITORY" '
        .path == $path and .event == "workflow_dispatch" and
        .head_repository.full_name == $repo and .head_branch == "main" and
        .conclusion == "success"' >/dev/null
mkdir candidates
cd candidates
for arch in aarch64 x86_64; do
    target="$arch-apple-darwin"
    gh run download "$BUILD_ID" --repo "$GITHUB_REPOSITORY" --name "$target" --dir "$target"
    (
        cd "$target"
        if [[ $PRODUCT == downloads ]]; then
            ditto -x -k Weirdware.zip .
            test -x Weirdware.app/Contents/MacOS/weirdo
        else
            archive=("$PRODUCT"-*-"$target".tar.xz)
            [[ ${#archive[@]} == 1 ]]
            shasum -a 256 -c "$archive.sha256"
            tar -xJf "$archive"
        fi
    )
done

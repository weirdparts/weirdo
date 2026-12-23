#!/bin/bash
# Reuse only the tested Linux job from the repo's main-branch toolchain workflow.
# Mac jobs can still be queued. No compiler or Cloudflare credentials are needed.
set -euo pipefail
target=x86_64-unknown-linux-gnu
out="$RUNNER_TEMP/fabric"
mkdir -p "$out"
reuse() {
    local run sha
    read -r run sha < <(gh api "repos/$GITHUB_REPOSITORY/actions/workflows/ag32-fabric.yml/runs?branch=main&event=workflow_dispatch&per_page=1" \
        --jq '.workflow_runs[] | [.id,.head_sha] | @tsv') || return 1
    gh run view "$run" --json jobs --jq '.jobs[] | select(.name | contains("x86_64-unknown-linux-gnu")) | .conclusion' |
        grep -qx success || return 1
    git cat-file -e "$sha^{commit}" 2>/dev/null ||
        git fetch --quiet --no-tags --depth=1 origin "$sha" || return 1
    git diff --quiet "$sha" HEAD -- Cargo.toml Cargo.lock rust-toolchain.toml \
        crates/weird-agrv2k toolchains/yosys scripts/package-ag32-fabric.sh || return 1
    gh run download "$run" --name "$target" --dir "$out" || return 1
    echo "Reusing the tested AG32 engine from run $run."
}
if ! reuse; then
    echo "No matching artifact. Building the AG32 engine from source."
    unset GH_TOKEN
    sudo apt-get update
    sudo apt-get install -y bison flex libfl-dev m4 cmake pkg-config
    pip install ziglang==0.17.1 cargo-zigbuild==0.24.1
    mkdir -p "$RUNNER_TEMP/bin"
    printf '#!/bin/sh\nexec python3 -m ziglang "$@"\n' > "$RUNNER_TEMP/bin/zig"
    chmod +x "$RUNNER_TEMP/bin/zig"
    export PATH="$RUNNER_TEMP/bin:$PATH"
    GLIBC=2.28 sh scripts/package-ag32-fabric.sh "$target" "$out"
fi
cd "$out"
sha256sum -c -- *.tar.xz.sha256
tar -xJf ./*.tar.xz --strip-components=1
test -x bin/ag32-fabric
echo "WEIRDO_AG32_FABRIC=$out" >> "$GITHUB_ENV"

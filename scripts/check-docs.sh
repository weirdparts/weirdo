#!/bin/sh
# Build the docs site (with internal link validation) and check relative links
# in the repository's Markdown files. Run from any directory.
set -eu
cd "$(dirname "$0")/.."

python3 scripts/check-md-links.py

node --test web/test/*.test.js

cd docs
pnpm install --frozen-lockfile
pnpm build
